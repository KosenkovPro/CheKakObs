use super::*;

// Reflect HSL lightness without changing hue, saturation or alpha. The two
// extrema swap around 255, so a second pass restores every channel exactly.
fn reflect(pixel: &mut [u8; 4]) {
    let [a, b, c, _] = *pixel;
    let low = a.min(b).min(c);
    let high = a.max(b).max(c);
    for channel in &mut pixel[..3] {
        *channel = (255 - high) + (*channel - low);
    }
}

pub(super) fn adapted(image: &RenderImage, width: u32, height: u32) -> Option<Arc<RenderImage>> {
    let mut buffer = image.as_bytes(0)?.to_vec();
    for pixel in buffer.as_chunks_mut::<4>().0 {
        reflect(pixel);
    }
    let frame = image::RgbaImage::from_raw(width, height, buffer)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(frame)])))
}

impl Desk {
    // Limit temporary storage to one new bitmap per viewer. A page may
    // have been replaced, evicted, or moved while the worker was running.
    pub(super) fn update_pdf_colors(&mut self, dark: bool, cx: &mut Context<Self>) {
        if self.pdf.tinting {
            return;
        }
        let Some((key, page)) = self
            .pdf
            .cache
            .iter()
            .filter_map(|(k, c)| Some((k, c.result.as_ref().ok()?)))
            .filter(|(_, p)| p.darkened != dark)
            .min_by_key(|(k, _)| {
                self.pdf
                    .active
                    .as_ref()
                    .is_none_or(|t| t.path != k.0 || t.page != k.1 || k.2)
            })
        else {
            return;
        };
        let key = key.clone();
        let image = page.image.clone();
        let identity = Arc::downgrade(&image);
        let (width, height) = (page.width, page.height);
        self.pdf.tinting = true;
        let work = cx
            .background_executor()
            .spawn(async move { adapted(&image, width, height) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |desk, cx| {
                desk.pdf.tinting = false;
                if dark == (desk.appearance.pdf_adapt_theme && !desk.appearance.light)
                    && let Some(entry) = desk.pdf.cache.get_mut(&key)
                    && let Ok(page) = &mut entry.result
                    && identity.ptr_eq(&Arc::downgrade(&page.image))
                {
                    if let Some(next) = result {
                        cx.drop_image(std::mem::replace(&mut page.image, next), None);
                        page.darkened = dark;
                    } else {
                        // Never retry an invalid frame on every repaint.
                        cx.drop_image(page.image.clone(), None);
                        entry.result = Err("PDF image unavailable".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::reflect;

    #[test]
    fn page_colors_round_trip_without_changing_alpha() {
        for (original, expected) in [
            ([255, 255, 255, 255], [0, 0, 0, 255]),
            ([10, 25, 90, 128], [165, 180, 245, 128]),
            ([0, 110, 255, 0], [0, 110, 255, 0]),
        ] {
            let mut pixel = original;
            reflect(&mut pixel);
            assert_eq!(pixel, expected);
            reflect(&mut pixel);
            assert_eq!(pixel, original);
        }
    }
}
