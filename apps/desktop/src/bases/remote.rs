//! External covers are opt-in per URL. No network activity during indexing,
//! rendering, hover, or MCP inspection. Keep only bounded raster thumbnails.
use super::*;
use std::collections::VecDeque;

#[derive(Default)]
pub(crate) struct RemoteCovers {
    images: VecDeque<(String, Arc<RenderImage>)>,
    pending: Option<String>,
    failed: Option<String>,
    session: Arc<()>,
}

pub(crate) fn remote_image(path: &str) -> bool {
    path.starts_with("https://") || path.starts_with("http://")
}

impl RemoteCovers {
    pub(crate) fn clear(&mut self, cx: &mut App) {
        for (_, image) in self.images.drain(..) {
            cx.drop_image(image, None);
        }
        *self = Self::default();
    }

    pub(crate) fn state(&self, url: &str) -> &'static str {
        if self.pending.as_deref() == Some(url) {
            "loading"
        } else if self.failed.as_deref() == Some(url) {
            "failed"
        } else if self.images.iter().any(|(key, _)| key == url) {
            "loaded"
        } else {
            "notLoaded"
        }
    }

    fn image(&self, url: &str) -> Option<Arc<RenderImage>> {
        self.images
            .iter()
            .find(|(key, _)| key == url)
            .map(|(_, image)| image.clone())
    }
}

fn fetch(url: &str) -> Option<Arc<RenderImage>> {
    let mut response = crate::updates::http_agent(url.starts_with("https://"))
        .get(url)
        .header("Accept", "image/png,image/jpeg,image/webp,image/gif")
        .header("Accept-Encoding", "identity")
        .call()
        .ok()?;
    // The dialog approved this exact destination only. The agent has
    // automatic redirects disabled.
    if response.status().as_u16() != 200 {
        return None;
    }
    let mime = response
        .headers()
        .get("content-type")?
        .to_str()
        .ok()?
        .split(';')
        .next()?
        .trim()
        .to_ascii_lowercase();
    let name = match mime.as_str() {
        "image/png" => "cover.png",
        "image/jpeg" => "cover.jpg",
        "image/webp" => "cover.webp",
        "image/gif" => "cover.gif",
        _ => return None,
    };
    let bytes = response
        .body_mut()
        .with_config()
        .limit(4 << 20)
        .read_to_vec()
        .ok()?;
    crate::pictures::hover_image(name, &bytes)
        .ok()
        .map(|(image, _)| image)
}

impl Desk {
    pub(super) fn allows_cover(&self, url: &str) -> bool {
        self.workspace.web
            && vault::web::Filter::parse(&self.workspace.web_domains)
                .is_ok_and(|filter| !filter.blocks(url))
    }

    pub(crate) fn can_load_image(&self, url: &str) -> bool {
        self.pictures.remote_covers.pending.is_none()
            && self.allows_cover(url)
            && matches!(
                self.pictures.remote_covers.state(url),
                "notLoaded" | "failed"
            )
    }

    pub(crate) fn remote_image_tile(&self, frame: Div, url: &str) -> Div {
        let cache = &self.pictures.remote_covers;
        if !self.allows_cover(url) {
            return frame.child("×");
        }
        if let Some(image) = cache.image(url) {
            return frame.child(img(image).size_full().object_fit(ObjectFit::Contain));
        }
        frame.child(match cache.state(url) {
            "loading" => "…",
            "failed" => "!",
            _ => "↗",
        })
    }

    pub(crate) fn remote_cover_frame(&self, frame: Div, url: &str, contain: bool) -> Div {
        let cache = &self.pictures.remote_covers;
        let lang = self.appearance.language;
        let label = if !self.allows_cover(url) {
            lang.text("Загрузка запрещена настройками", "Blocked by web settings")
        } else if let Some(image) = cache.image(url) {
            return frame.child(img(image).size_full().object_fit(if contain {
                ObjectFit::Contain
            } else {
                ObjectFit::Cover
            }));
        } else if cache.pending.as_deref() == Some(url) {
            lang.text("Загрузка…", "Loading…")
        } else if cache.failed.as_deref() == Some(url) {
            lang.text("Не удалось загрузить обложку", "Could not load cover")
        } else {
            lang.text("Внешняя обложка", "Remote cover")
        };
        frame.text_xs().child(label)
    }

    pub(crate) fn request_remote_cover(
        &mut self,
        url: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.allows_cover(url) || vault::web::address(url).as_deref() != Ok(url) {
            return Err("Cover URL blocked or web viewer disabled");
        }
        let cache = &mut self.pictures.remote_covers;
        if cache.pending.is_some() {
            return Err("Wait for the current cover request");
        }
        if cache.image(url).is_some() {
            return Ok(());
        }
        let lang = self.appearance.language;
        let prompt = lang.text(
            "Загрузить изображение? Сайт получит ваш IP-адрес и этот запрос.",
            "Load this image? The site will receive your IP address and this request.",
        );
        if rfd::MessageDialog::new()
            .set_title(lang.text("Внешняя обложка", "Remote cover"))
            .set_description(format!("{prompt}\n\n{url}"))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show()
            != rfd::MessageDialogResult::Yes
        {
            return Err("Cover request cancelled");
        }
        let url = url.to_owned();
        let session = Arc::downgrade(&cache.session);
        cache.pending = Some(url.clone());
        cache.failed = None;
        let job = cx.background_executor().spawn(async move {
            let result = fetch(&url);
            (url, result)
        });
        cx.spawn(async move |desk, cx| {
            let (url, result) = job.await;
            let _ = desk.update(cx, |desk, cx| {
                let allowed = desk.allows_cover(&url);
                let cache = &mut desk.pictures.remote_covers;
                if !session.ptr_eq(&Arc::downgrade(&cache.session)) {
                    return;
                }
                cache.pending = None;
                if allowed {
                    if let Some(image) = result {
                        if cache.images.len() >= 16
                            && let Some((_, old)) = cache.images.pop_front()
                        {
                            cx.drop_image(old, None);
                        }
                        cache.images.push_back((url, image));
                    } else {
                        cache.failed = Some(url);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        Ok(())
    }
}
