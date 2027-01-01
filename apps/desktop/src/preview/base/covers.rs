use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Covers {
    loaded: BTreeMap<String, vault::Result<Arc<RenderImage>>>,
    task: Option<Task<()>>,
    requested: usize,
}

impl Snapshot {
    pub(in crate::preview) fn clear_covers(&mut self, cx: &mut App) {
        let covers = std::mem::take(&mut self.covers);
        for image in covers.loaded.into_values().flatten() {
            cx.drop_image(image, None);
        }
    }

    pub(in crate::preview) fn cover_progress(&self) -> serde_json::Value {
        let loaded = &self.covers.loaded;
        serde_json::json!({"pending":loaded.len()<self.covers.requested,"total":self.covers.requested,
            "ready":loaded.values().filter(|v|v.is_ok()).count(),
            "failed":loaded.iter().filter_map(|(path,r)|r.is_err().then_some(path)).collect::<Vec<_>>()})
    }

    pub(super) fn image_strip(&self, paths: &[String], desk: &Desk) -> Div {
        let mut strip = div().flex().flex_wrap().gap_1().max_w_full().items_center();
        for path in paths.iter().take(4) {
            let frame = div()
                .w(px(56.))
                .h(px(42.))
                .max_w_full()
                .rounded_md()
                .overflow_hidden();
            if crate::bases::remote_image(path) {
                strip = strip.child(desk.remote_image_tile(frame, path));
                continue;
            }
            strip = strip.child(match self.covers.loaded.get(path) {
                Some(Ok(image)) => frame.child(
                    img(image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                ),
                _ => frame.text_xs().truncate().child(path.clone()),
            });
        }
        if paths.len() > 4 {
            strip = strip.child(format!("+{}", paths.len() - 4));
        }
        strip
    }

    pub(super) fn cover_frame(
        &self,
        cover: &Cover,
        aspect: f32,
        contain: bool,
        desk: &Desk,
    ) -> Div {
        let frame = div()
            .flex_none()
            .w_full()
            .aspect_ratio(aspect)
            .bg(desk.selected())
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden();
        let lang = desk.appearance.language;
        let unavailable = lang.text("Нет локальной обложки", "Local cover unavailable");
        match cover {
            Cover::Color(c) => frame.bg(rgb(*c)),
            Cover::Remote(url) => desk.remote_cover_frame(frame, url, contain),
            Cover::Unavailable => frame.text_xs().child(unavailable),
            Cover::Image(path) => match self.covers.loaded.get(path) {
                Some(Ok(image)) => {
                    frame.child(img(image.clone()).size_full().object_fit(if contain {
                        ObjectFit::Contain
                    } else {
                        ObjectFit::Cover
                    }))
                }
                Some(Err(_)) => frame.text_xs().child(unavailable),
                None => frame.text_xs().child(lang.text("Загрузка…", "Loading…")),
            },
        }
    }
}

impl Desk {
    pub(in crate::preview) fn load_preview_covers(&mut self, cx: &mut Context<Self>) {
        let Some(h) = self.hover.as_mut() else { return };
        let Some(Ok(data)) = &mut h.result else {
            return;
        };
        let Some(base) = data.base.as_mut() else {
            return;
        };
        base.clear_covers(cx);
        let mut paths = Vec::new();
        for row in data.pages.indices() {
            if let Some(Cover::Image(path)) = &base.rows[row].cover
                && !paths.contains(path)
            {
                paths.push(path.clone());
            }
        }
        for row in data.pages.indices() {
            for path in base.rows[row]
                .images
                .values()
                .flat_map(|items| items.iter().take(4))
            {
                if paths.len() >= 32 {
                    break;
                }
                if !crate::bases::remote_image(path) && !paths.contains(path) {
                    paths.push(path.clone());
                }
            }
        }
        if paths.is_empty() {
            return;
        }
        let vault = self.v.clone();
        let generation = Arc::downgrade(&h.generation);
        base.covers.requested = paths.len();
        base.covers.task = Some(cx.spawn(async move |this, cx| {
            // Decode in display order, never holding more than one full-size source.
            for path in paths {
                if generation.strong_count() == 0 {
                    break;
                }
                let v = vault.clone();
                let key = path.clone();
                let token = generation.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let bytes = v.image_bytes(&key)?;
                        if token.strong_count() == 0 {
                            return Err("Preview closed".into());
                        }
                        pictures::hover_image(&key, &bytes).map(|(image, _)| image)
                    })
                    .await;
                let active = this.update(cx, |desk, cx| {
                    let Some(h) = desk
                        .hover
                        .as_mut()
                        .filter(|h| generation.ptr_eq(&Arc::downgrade(&h.generation)))
                    else {
                        return false;
                    };
                    let Some(Ok(data)) = &mut h.result else {
                        return false;
                    };
                    let Some(base) = data.base.as_mut() else {
                        return false;
                    };
                    base.covers.loaded.insert(path, result);
                    cx.notify();
                    true
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
            }
        }));
    }
}
