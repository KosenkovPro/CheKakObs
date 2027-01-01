use super::*;

fn stamp(ms: u64) -> String {
    format!("{}:{:02}.{:03}", ms / 60000, ms / 1000 % 60, ms % 1000)
}

impl Desk {
    pub(super) fn media_preview_card(
        &self,
        media: &vault::MediaPreview,
        card: Size<Pixels>,
        picture: Option<&(Arc<RenderImage>, [u32; 2])>,
        pending: bool,
    ) -> AnyElement {
        let lang = self.appearance.language;
        let width = card.width;
        let mut title = if media.video {
            lang.text("Видео", "Video")
        } else {
            lang.text("Аудио", "Audio")
        }
        .to_owned();
        if let Some(duration) = media.duration_ms {
            title.push_str(&format!(" · {}", stamp(duration)));
        }
        if let Some(rate) = media.sample_rate {
            title.push_str(&format!(" · {rate} {}", lang.text("Гц", "Hz")));
        }
        if media.video {
            title.push_str(&format!(" · {:.2} MiB", media.bytes as f64 / 1048576.));
        }
        let mut body = div().flex().flex_col().gap_2().text_sm();
        if let Some((frame, dims)) = picture {
            let reserve = if !media.time.is_explicit() {
                48.
            } else {
                76.
            };
            if card.height >= px(112. + reserve) {
                let fit = picture_size(size(width, card.height - px(reserve)), *dims);
                body = body.child(
                    div().flex().justify_center().child(
                        img(frame.clone())
                            .w(fit.width)
                            .h(fit.height)
                            .object_fit(ObjectFit::Contain),
                    ),
                );
            }
        } else if pending {
            body = body.child(
                div()
                    .text_color(self.muted_text())
                    .child(lang.text("Загрузка кадра…", "Loading frame…")),
            );
        }
        body = body.child(title);
        if media.time.is_explicit() {
            body = body.child(
                div()
                    .text_color(self.accent())
                    .child(media.time.segment_label()),
            );
        }
        if media.video
            && let Some(duration) = media.duration_ms.filter(|ms| *ms > 0)
        {
            let (start, end) = media.time.milliseconds();
            let ratio = |ms: u64| (ms.min(duration) as f64 / duration as f64) as f32;
            let left = ratio(start);
            let right = ratio(end.unwrap_or(duration));
            body = body.child(
                div()
                    .flex()
                    .w_full()
                    .h(px(6.))
                    .rounded_sm()
                    .overflow_hidden()
                    .bg(self.chrome_line())
                    .child(div().w(relative(left)))
                    .child(
                        div()
                            .h_full()
                            .w(relative((right - left).max(0.)))
                            .bg(self.accent()),
                    ),
            );
        }
        if !media.peaks.is_empty() {
            let step = (f32::from(width) - 32.) / media.peaks.len() as f32;
            let bar = px((step * 0.76).clamp(0.5, 12.));
            let (start, _) = media.time.milliseconds();
            body = body
                .child(
                    div()
                        .flex()
                        .w_full()
                        .h(px(64.))
                        .items_center()
                        .justify_between()
                        .children(media.peaks.iter().map(|peak| {
                            div()
                                .w(bar)
                                .h(px((peak.sqrt() * 62.).max(2.)))
                                .rounded_sm()
                                .bg(self.accent())
                        })),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_xs()
                        .text_color(self.muted_text())
                        .child(stamp(start))
                        .child(stamp(start.saturating_add(media.waveform_ms))),
                );
        }
        body.into_any_element()
    }
}
