//! CPU rasterizer, called only inside the PDF child process.
use super::Frame;
use hayro::{
    PixmapSettings, RenderCache, hayro_syntax::Pdf, vello_cpu::color::palette::css::WHITE,
};

pub(super) fn raster(
    bytes: Vec<u8>,
    number: u32,
    bounds: [f32; 2],
    geometry: bool,
) -> vault::Result<Frame> {
    let doc = Pdf::new(bytes)
        .map_err(|_| "Не удалось открыть PDF · проверьте документ и защиту паролем")?;
    let pages = doc.pages();
    let count = u32::try_from(pages.len()).map_err(|_| "Слишком много страниц PDF")?;
    if number == 0 || number > count {
        return Err(format!("Страница {number} вне документа · всего {count}"));
    }
    let page = pages
        .iter()
        .nth(number as usize - 1)
        .ok_or("Страница PDF не найдена")?;
    let (width, height) = page.render_dimensions();
    if ![width, height].into_iter().all(|n| n.is_finite() && n > 0.) {
        return Err("Неверный размер страницы".into());
    }
    // Hayro truncates scaled dimensions to u16. Aim slightly inside the pixel
    // interval to avoid dropping the last column to floating point roundoff.
    let scale = (bounds[0] / width).min(bounds[1] / height);
    let factor = |size: f32, limit: f32| -> vault::Result<f32> {
        let pixels = (size * scale).round().clamp(1., limit);
        let f = (pixels + 0.001) / size;
        if !f.is_finite() || f <= 0. || !(1.0..limit + 1.).contains(&(size * f)) {
            return Err("Неподдерживаемый масштаб страницы PDF".into());
        }
        Ok(f)
    };
    let settings = PixmapSettings {
        x_scale: factor(width, bounds[0])?,
        y_scale: factor(height, bounds[1])?,
        bg_color: WHITE,
    };
    let pixmap = hayro::render(
        page,
        &RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &settings,
    );
    let png = pixmap
        .into_png()
        .map_err(|_| "Не удалось закодировать изображение страницы")?;
    if png.is_empty() || png.len() > 24 << 20 {
        return Err("Недопустимый размер изображения PDF".into());
    }
    let metadata = if geometry {
        vault::PdfGeometry::from_document(&doc, number, count)
    } else {
        None
    };
    Ok(Frame {
        png,
        count,
        metadata,
    })
}
