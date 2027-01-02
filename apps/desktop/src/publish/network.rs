use super::*;
use base64::Engine;
use ureq::http::{HeaderValue, Request};
use vault::publish::{EDITION_LIMIT, EDITION_PREFIX};

#[derive(Clone, PartialEq, Eq)]
struct Page {
    tag: String,
    size: usize,
    title: String,
    same: bool,
}
#[derive(Clone)]
pub(super) struct Review {
    url: String,
    page: Option<Page>,
}
impl Review {
    pub(super) fn status(&self) -> &'static str {
        match &self.page {
            None => "empty",
            Some(page) if page.same => "same",
            Some(_) => "different",
        }
    }
}
pub(super) struct Form {
    address: Entity<InputState>,
    password: Entity<InputState>,
    pub(super) review: Option<Review>,
    deleting: bool,
    pub(super) offset: usize,
    pub(super) done: Option<bool>,
}
impl Form {
    pub(super) fn mcp_state(
        &self,
        cx: &App,
        edition: &Edition,
        current: bool,
        actions: &mut Vec<&'static str>,
    ) -> serde_json::Value {
        let address = vault::publish::site_url(&self.address.read(cx).value()).ok();
        let ready = address.is_some() && !self.password.read(cx).value().is_empty();
        let review = self.review.as_ref();
        if self.done == Some(true) {
            actions.push("copySiteUrl");
        } else if self.done.is_none() {
            actions.push("back");
            if self.deleting {
                actions.push("cancelRemoval");
                if ready {
                    actions.push("confirmRemoval");
                }
            } else if let Some(review) = review {
                if review.page.is_some() {
                    actions.push("requestRemoval");
                }
                if ready && current && edition.files() > 0 {
                    actions.push(if review.status() == "same" {
                        "rememberMatch"
                    } else {
                        "uploadSite"
                    });
                }
            } else if ready {
                actions.push("compareSite");
            }
        }
        serde_json::json!({
            "files":edition.files(),"bytes":edition.bytes(),"htmlBlake3":edition.html_digest(),
            "serverState":review.map(Review::status),"published":self.done,
            "siteUrl":address,"credentialsReady":ready,"confirmRemoval":self.deleting,
            "serverTag":review.and_then(|r| r.page.as_ref()).map(|p| &p.tag),
            "manualCredentials":true,"matchesSetting":current
        })
    }

    pub(super) fn set_removal(&mut self, value: bool) {
        self.deleting = value;
    }

    pub(super) fn verified_url(&self) -> Option<String> {
        self.review
            .as_ref()
            .filter(|_| self.done == Some(true))
            .map(|r| r.url.clone())
    }

    pub(super) fn composing(&self, cx: &App) -> bool {
        self.address.read(cx).is_composing() || self.password.read(cx).is_composing()
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Inspect,
    Remember,
    Upload,
    Remove,
}

struct Client {
    agent: ureq::Agent,
    auth: HeaderValue,
    url: String,
}
impl Client {
    fn request(&self, method: &'static str) -> ureq::http::request::Builder {
        Request::builder()
            .method(method)
            .uri(self.url.as_str())
            .header("authorization", self.auth.clone())
            .header("x-chekakobs-review", "1")
            .header("cache-control", "no-cache")
            .header("accept-encoding", "identity")
    }

    fn fetch(&self, edition: &Edition) -> vault::Result<Option<Page>> {
        let req = self
            .request("GET")
            .body(())
            .map_err(|_| "Проверьте адрес сервера")?;
        let mut response = self
            .agent
            .run(req)
            .map_err(|_| "Не удалось прочитать сайт через HTTPS")?;
        if response
            .headers()
            .get("x-chekakobs-publish")
            .is_none_or(|v| v != "1")
        {
            return Err("Адрес не подтверждён сервером CheKak Publish".into());
        }
        match response.status().as_u16() {
            404 => return Ok(None),
            200 => {}
            401 | 403 => return Err("Проверьте пароль публикации".into()),
            n => return Err(format!("Сервер публикации · HTTP {n}")),
        }
        let tag = response
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .filter(|v| v.starts_with("\"page-") && v.ends_with('"') && v.len() <= 128)
            .ok_or("Нет версии сайта")?
            .to_owned();
        let data = response
            .body_mut()
            .with_config()
            .limit(EDITION_LIMIT as u64)
            .read_to_vec()
            .map_err(|_| "Не удалось прочитать HTML до 32 МиБ")?;
        let text = std::str::from_utf8(&data).map_err(|_| "Некорректная кодировка сайта")?;
        let title = text
            .strip_prefix(EDITION_PREFIX)
            .and_then(|s| s.strip_prefix("<title>"))
            .and_then(|s| s.split_once("</title>"))
            .ok_or("Сервер вернул неизвестный формат страницы")?
            .0;
        Ok(Some(Page {
            tag,
            size: data.len(),
            title: title
                .chars()
                .filter(|c| !c.is_control())
                .take(160)
                .collect(),
            same: text == edition.html(),
        }))
    }

    fn change(&self, expected: &Review, action: Action, edition: &Edition) -> vault::Result<()> {
        let mut builder = self.request(match action {
            Action::Remove => "DELETE",
            Action::Upload => "PUT",
            Action::Inspect | Action::Remember => return Err("Доступно только сравнение".into()),
        });
        if let Some(page) = &expected.page {
            builder = builder.header("if-match", &page.tag);
        } else if action == Action::Upload {
            builder = builder.header("if-none-match", "*");
        } else {
            return Err("Сайт уже снят".into());
        }
        let result = if action == Action::Remove {
            self.agent
                .run(builder.body(()).map_err(|_| "Ошибка запроса")?)
        } else {
            self.agent.run(
                builder
                    .header("content-type", "text/html; charset=utf-8")
                    .body(edition.html().as_bytes())
                    .map_err(|_| "Ошибка запроса")?,
            )
        };
        let response =
            result.map_err(|_| "Ответ не получен. Проверьте состояние сайта перед повтором")?;
        match response.status().as_u16() {
            201 | 204 => Ok(()),
            412 => Err("Версия сайта изменилась. Повторите сравнение".into()),
            n => Err(format!("Публикация не подтверждена · HTTP {n}")),
        }
    }
}

fn execute(
    v: &Vault,
    plan: &Plan,
    edition: &Edition,
    url: String,
    password: String,
    action: Action,
    expected: Option<Review>,
) -> vault::Result<(Review, String)> {
    // Check the reviewed endpoint before even the authenticated comparison.
    match (action, expected.as_ref()) {
        (Action::Inspect, None) => {}
        (Action::Upload | Action::Remove | Action::Remember, Some(review)) if review.url == url => {
        }
        _ => return Err("Адрес изменился. Повторите сравнение".into()),
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(format!("ckobs:{password}"));
    let mut auth =
        HeaderValue::from_str(&format!("Basic {encoded}")).map_err(|_| "Проверьте пароль")?;
    auth.set_sensitive(true);
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build()
        .new_agent();
    let client = Client {
        agent,
        auth,
        url: url.clone(),
    };
    let page = client.fetch(edition)?;
    if action == Action::Inspect {
        return Ok((Review { url, page }, String::new()));
    }
    let expected = expected.ok_or("Сравните сайт с просмотром")?;
    if expected.url != url || expected.page != page {
        return Err("Сайт изменился. Повторите сравнение".into());
    }
    if matches!(action, Action::Upload | Action::Remember) {
        plan.verify_publication(v, edition)?;
        let same = page.as_ref().is_some_and(|p| p.same);
        if action == Action::Remember {
            if !same {
                return Err("Сайт отличается от просмотра. Повторите сравнение".into());
            }
            plan.remember_upload(v, edition, Some(&url))?;
            return Ok((expected, String::new()));
        }
        if same {
            return Err("Сайт уже совпадает. Повторите сравнение".into());
        }
    }
    client.change(&expected, action, edition)?;
    let page = client
        .fetch(edition)
        .map_err(|e| format!("Запрос принят, результат не проверен · {e}"))?;
    let message = if action == Action::Remove {
        if page.is_some() {
            return Err("Снятие публикации не подтверждено".into());
        }
        match plan.remember_removal(v, &url) {
            Ok(()) => "Сайт снят с публикации".to_owned(),
            Err(e) => format!("Сайт снят с публикации, локальный список не обновлён · {e}"),
        }
    } else {
        if !page.as_ref().is_some_and(|p| p.same) {
            return Err("Содержимое после отправки не совпало с просмотром".into());
        }
        match plan.remember_upload(v, edition, Some(&url)) {
            Ok(()) => "Сайт опубликован. Содержимое проверено".to_owned(),
            Err(e) => format!("Сайт опубликован, выбор файлов не сохранён · {e}"),
        }
    };
    Ok((Review { url, page }, message))
}

impl Desk {
    pub(super) fn open_publication_network(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.publish else { return };
        if p.busy || p.note.is_some() || p.network.is_some() || p.edition.is_none() {
            return;
        }
        let address = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("https://site.example.org:9443/index.html")
                .validate(|s, _| s.len() <= 4096 && !s.chars().any(char::is_control))
        });
        let password = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Пароль CheKak Publish")
                .masked(true)
                .validate(|s, _| s.len() <= 512 && !s.chars().any(char::is_control))
        });
        address.update(cx, |field, cx| field.focus(w, cx));
        p.visual = None;
        p.error.clear();
        p.network = Some(Form {
            address,
            password,
            review: None,
            deleting: false,
            offset: 0,
            done: None,
        });
        cx.notify();
    }

    pub(super) fn send_publication(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(p) = &mut self.publish else { return };
        let (Some(form), Some(plan), Some(edition)) =
            (&mut p.network, p.plan.clone(), p.edition.clone())
        else {
            return;
        };
        if p.busy
            || form.composing(cx)
            || form.done.is_some()
            || (action == Action::Remove) != form.deleting
            || (action != Action::Inspect) != form.review.is_some()
        {
            return;
        }
        let url = match vault::publish::site_url(&form.address.read(cx).value()) {
            Ok(url) => url,
            Err(e) => {
                p.error = e;
                cx.notify();
                return;
            }
        };
        let password = form.password.read(cx).value().to_string();
        if password.is_empty() {
            p.error = "Введите пароль публикации".into();
            cx.notify();
            return;
        }
        if matches!(action, Action::Upload | Action::Remember)
            && edition.strict_line_breaks() != self.workspace.strict_line_breaks
        {
            p.error = "Обновите просмотр после изменения настроек".into();
            cx.notify();
            return;
        }
        let expected = form.review.clone();
        let token = p.token.clone();
        let v = self.v.clone();
        p.error.clear();
        p.busy = true;
        p.review_version += 1;
        cx.notify();
        let job = cx
            .background_executor()
            .spawn(async move { execute(&v, &plan, &edition, url, password, action, expected) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = &mut s.publish else { return };
                if !Arc::ptr_eq(&token, &p.token) {
                    return;
                }
                let Some(form) = &mut p.network else { return };
                p.busy = false;
                form.deleting = false;
                match result {
                    Ok((review, message)) => {
                        form.review = Some(review);
                        let message = if action == Action::Remember {
                            s.appearance.language.text(
                                "Совпадение подтверждено. Адрес и список файлов сохранены в профиле.",
                                "Match verified. Site URL and file list saved in this profile.",
                            ).to_owned()
                        } else {
                            message
                        };
                        if action != Action::Inspect {
                            form.done = Some(action != Action::Remove);
                            s.status = message.clone();
                        }
                        p.error = message;
                    }
                    Err(e) => {
                        form.review = None;
                        p.error = e;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Desk {
    pub(super) fn network_view(
        &self,
        p: &Panel,
        form: &Form,
        e: &Edition,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .bg(self.selected())
                .hover(|b| b.bg(self.accent()))
                .child(label)
        };
        let mut actions = div().flex().flex_wrap().gap_2();
        let mut header = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_xl().child("CheKak Publish"))
            .child(format!(
                "{} · {} {} · {} {}",
                lang.text("Один HTML", "Single HTML"),
                e.files(),
                lang.text("источников", "sources"),
                e.bytes(),
                lang.text("байт", "bytes")
            ));
        if p.busy {
            header = header.child(lang.text("Ожидаем ответ сервера…", "Waiting for server…"));
        } else if let Some(review) = &form.review {
            header = header.child(review.url.clone());
            if let Some(page) = &review.page {
                header = header.child(format!(
                    "{} · {} · {} {}",
                    lang.text("На сервере", "Online"),
                    page.title,
                    page.size,
                    lang.text("байт", "bytes")
                ));
            }
            if form.done.is_some() {
                if form.done == Some(true) {
                    let url = review.url.clone();
                    actions = actions.child(
                        button("pub-copy", lang.text("Копировать адрес", "Copy URL")).on_click(
                            cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                            }),
                        ),
                    );
                }
            } else if form.deleting {
                header=header.child(lang.text("Снять весь сайт с публикации? Локальные файлы сохранятся. Читатели могли сохранить копии.",
                    "Remove the entire public site? Local files will remain. Readers may already have copies."));
                actions = actions
                    .child(
                        button(
                            "pub-remove-confirm",
                            lang.text("Да, снять сайт", "Confirm removal"),
                        )
                        .on_click(
                            cx.listener(|s, _, _, cx| s.send_publication(Action::Remove, cx)),
                        ),
                    )
                    .child(
                        button("pub-remove-cancel", lang.text("Отмена", "Cancel")).on_click(
                            cx.listener(|s, _, _, cx| {
                                if let Some(f) = s.publish.as_mut().and_then(|p| p.network.as_mut())
                                {
                                    f.deleting = false;
                                    cx.notify();
                                }
                            }),
                        ),
                    );
            } else {
                if review.status() == "same" {
                    header = header.child(lang.text(
                        "Содержимое совпадает. Отправка не требуется.",
                        "Already up to date. No upload required.",
                    ));
                    if e.files() > 0 {
                        header = header.child(lang.text(
                            "Можно повторно сверить сайт и заменить адрес и список файлов последней публикации в профиле. Пароль не сохраняется.",
                            "Recheck the site and replace the last published URL and file list in this profile. The password is not saved.",
                        ));
                        actions = actions.child(
                            button(
                                "pub-remember",
                                lang.text("Сохранить совпадение", "Save verified match"),
                            )
                            .on_click(
                                cx.listener(|s, _, _, cx| s.send_publication(Action::Remember, cx)),
                            ),
                        );
                    }
                } else if e.files() > 0 {
                    header=header.child(lang.text("После отправки все посетители смогут прочитать страницу и сохранить встроенные изображения. Проверьте список ниже. Адрес сайта и список файлов сохранятся в профиле без пароля.",
                        "Everyone can read the page and save its embedded images after upload. Review the list below. The profile will retain the site URL and file list without the password."));
                    let label = if review.page.is_some() {
                        lang.text("Заменить сайт", "Replace site")
                    } else {
                        lang.text("Опубликовать", "Publish")
                    };
                    actions = actions.child(
                        button("pub-send", label)
                            .bg(self.accent())
                            .text_color(rgb(0xffffff))
                            .on_click(
                                cx.listener(|s, _, _, cx| s.send_publication(Action::Upload, cx)),
                            ),
                    );
                } else {
                    header = header
                        .child(lang.text("Нет заметок для публикации", "No notes to publish"));
                }
                if review.page.is_some() {
                    actions = actions.child(
                        button("pub-remove", lang.text("Снять с публикации…", "Unpublish…"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(f) = s.publish.as_mut().and_then(|p| p.network.as_mut())
                                {
                                    f.deleting = true;
                                    cx.notify();
                                }
                            })),
                    );
                }
            }
        } else {
            header=header.child(lang.text("Укажите отдельный HTTPS-сервер CheKak Publish. Сравнение отправит данные входа и запросит текущую страницу. Заметки останутся на компьютере до подтверждения.",
                "Use a dedicated CheKak Publish HTTPS server. Comparison sends credentials and requests the current page. Notes stay local until confirmation."))
                .child(Input::new(&form.address)).child(Input::new(&form.password));
            actions = actions.child(
                button(
                    "pub-compare",
                    lang.text("Сравнить с сервером", "Compare with server"),
                )
                .on_click(cx.listener(|s, _, _, cx| s.send_publication(Action::Inspect, cx))),
            );
        }
        let mut list = div()
            .id(("publication-sources", form.offset))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        list = list.child(
            div()
                .text_sm()
                .text_color(self.muted_text())
                .child(lang.text("Состав локального просмотра", "Local preview sources")),
        );
        for path in e.sources().skip(form.offset).take(100) {
            let kind = if path.to_ascii_lowercase().ends_with(".md") {
                lang.text("Заметка", "Note")
            } else {
                lang.text("Изображение", "Image")
            };
            list = list.child(div().py_1().child(format!("{kind} · {path}")));
        }
        if !p.busy {
            for (id, label, target) in [
                ("pub-prev", "‹", form.offset.checked_sub(100)),
                (
                    "pub-next",
                    "›",
                    (form.offset + 100 < e.files()).then_some(form.offset + 100),
                ),
            ] {
                if let Some(offset) = target {
                    actions = actions.child(button(id, label).on_click(cx.listener(
                        move |s, _, _, cx| {
                            if let Some(f) = s.publish.as_mut().and_then(|p| p.network.as_mut()) {
                                f.offset = offset;
                                cx.notify();
                            }
                        },
                    )));
                }
            }
            if form.done.is_none() {
                actions = actions.child(
                    button("pub-back", lang.text("К просмотру", "Back to preview"))
                        .on_click(cx.listener(|s, _, w, cx| s.leave_network(w, cx))),
                );
            }
            actions = actions.child(
                button("pub-close", lang.text("Закрыть", "Close"))
                    .on_click(cx.listener(|s, _, w, cx| s.close_publish(w, cx))),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000077))
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(
                div()
                    .w_full()
                    .h_full()
                    .max_w(px(760.))
                    .max_h(px(680.))
                    .bg(self.panel())
                    .rounded_lg()
                    .shadow_lg()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(header)
                    .child(list)
                    .when(!p.error.is_empty(), |d| d.child(p.error.clone()))
                    .child(actions),
            )
    }
    pub(super) fn leave_network(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.publish
            && !p.busy
            && p.network.take().is_some()
        {
            p.error.clear();
            self.view_focus.focus(w, cx);
            cx.notify();
        }
    }
}
