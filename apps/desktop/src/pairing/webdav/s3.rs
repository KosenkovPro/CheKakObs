use super::*;
use ureq::http::{HeaderValue, Request};
use vault::pair::webdav::{S3, S3Request};

pub(super) struct Fields {
    pub region: Entity<InputState>,
    pub prefix: Entity<InputState>,
    pub token: Entity<InputState>,
}

impl Fields {
    pub fn inputs(&self) -> [&Entity<InputState>; 3] {
        [&self.region, &self.prefix, &self.token]
    }
    pub fn credentials(&self, cx: &App) -> (String, String, String) {
        (
            self.region.read(cx).value().trim().to_owned(),
            self.prefix.read(cx).value().to_string(),
            self.token.read(cx).value().to_string(),
        )
    }
    pub fn secrets(&self, password: &Entity<InputState>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Input::new(password))
            .child(Input::new(&self.token))
    }
}

pub(super) struct Client<'a> {
    pub bucket: S3,
    pub agent: &'a ureq::Agent,
}

impl Client<'_> {
    fn send(
        &self,
        request: S3Request,
        body: &[u8],
        limit: usize,
        tag: Option<&str>,
    ) -> vault::Result<Vec<u8>> {
        let method = request.method;
        let mut builder = Request::builder()
            .method(method)
            .uri(request.url)
            .header("Accept-Encoding", "identity");
        for (name, value) in request.headers {
            let mut field =
                HeaderValue::from_str(&value).map_err(|_| "Некорректное поле запроса S3")?;
            if matches!(name, "authorization" | "x-amz-security-token") {
                field.set_sensitive(true);
            }
            builder = builder.header(name, field);
        }
        let invalid = "Некорректный запрос S3";
        let result = if method == "PUT" {
            self.agent.run(builder.body(body).map_err(|_| invalid)?)
        } else {
            self.agent.run(builder.body(()).map_err(|_| invalid)?)
        };
        let mut response = match result {
            Err(ureq::Error::StatusCode(404)) if method == "HEAD" => return Ok(Vec::new()),
            Err(ureq::Error::StatusCode(409 | 412)) => {
                return Err("Объект S3 изменился. Повторите сравнение".into());
            }
            Err(ureq::Error::StatusCode(403)) => {
                return Err(
                    "S3 · HTTP 403 · Проверьте права, ключи, регион и часы компьютера".into(),
                );
            }
            Err(ureq::Error::StatusCode(code)) => {
                return Err(format!("S3 · {method} · HTTP {code}"));
            }
            Err(_) => return Err(format!("S3 · {method} · ошибка HTTPS")),
            Ok(response) => response,
        };
        let status = response.status().as_u16();
        match (method, status) {
            ("HEAD", _) => return Err("S3 не подтвердил отсутствие объекта".into()),
            ("DELETE", 204) => return Ok(Vec::new()),
            ("PUT", 200) if response.headers().contains_key("etag") => return Ok(Vec::new()),
            ("GET", 200) => {}
            _ => return Err(format!("Неожиданный ответ S3 · {method} · HTTP {status}")),
        }
        if let Some(tag) = tag
            && response
                .headers()
                .get("etag")
                .is_none_or(|v| v.as_bytes() != tag.as_bytes())
        {
            return Err("Версия S3 не подтверждена".into());
        }
        response
            .body_mut()
            .with_config()
            .limit(limit as u64)
            .read_to_vec()
            .map_err(|_| "Не удалось прочитать ответ S3 в пределах лимита".into())
    }
    pub fn list(&self, request: S3Request) -> vault::Result<Vec<u8>> {
        self.send(request, &[], MAX_RESPONSE, None)
    }
    pub fn get(&self, url: &str, tag: &str, limit: usize) -> vault::Result<Vec<u8>> {
        self.send(
            self.bucket.object("GET", url, Some(tag), &[])?,
            &[],
            limit,
            Some(tag),
        )
    }
    pub fn put(&self, url: &str, tag: Option<&str>, body: &[u8]) -> vault::Result<()> {
        self.send(self.bucket.object("PUT", url, tag, body)?, body, 0, None)
            .map(drop)
    }
    pub fn absent(&self, url: &str) -> vault::Result<()> {
        self.send(self.bucket.object("HEAD", url, None, &[])?, &[], 0, None)
            .map(drop)
    }
    pub fn remove(&self, url: &str, tag: &str) -> vault::Result<()> {
        self.send(
            self.bucket.object("DELETE", url, Some(tag), &[])?,
            &[],
            0,
            None,
        )
        .map(drop)
    }
}
