//! CPU rasterizer, called only inside the PDF child process.
use super::Frame;
use hayro::{
    PixmapSettings, RenderCache, hayro_syntax::Pdf, vello_cpu::color::palette::css::WHITE,
};

use hayro::hayro_syntax::{
    object::{Dict, Rect},
    page::{Page, Rotation},
};

// Render dimensions use the cropped area and can fall back to A4. Only
// report a physical sheet when the PDF actually declares a MediaBox.
fn physical_sheet(page: &Page<'_>) -> Option<[f64; 2]> {
    let raw = page.raw();
    let unit = if raw.contains_key(b"UserUnit") {
        f64::from(raw.get::<f32>(b"UserUnit")?)
    } else {
        1.
    };
    let mut node = raw.clone();
    for _ in 0..32 {
        if node.contains_key(b"MediaBox") {
            let rect = node.get::<Rect>(b"MediaBox")?;
            return physical_size(
                rect,
                unit,
                matches!(
                    page.rotation(),
                    Rotation::Horizontal | Rotation::FlippedHorizontal
                ),
            );
        }
        node = node.get::<Dict<'_>>(b"Parent")?;
    }
    None
}

fn physical_size(rect: Rect, unit: f64, swap: bool) -> Option<[f64; 2]> {
    let mut mm = [rect.width(), rect.height()].map(|pt| pt * unit * 25.4 / 72.);
    if unit <= 0. || !mm.iter().all(|x| x.is_finite() && *x > 0.) {
        return None;
    }
    if swap {
        mm.swap(0, 1);
    }
    Some(mm)
}

pub(super) fn raster(
    bytes: Vec<u8>,
    number: u32,
    bounds: [f32; 2],
    geometry: bool,
    proof: bool,
) -> vault::Result<Frame> {
    let doc = Pdf::new(bytes)
        .map_err(|_| "Не удалось открыть PDF · проверьте документ и защиту паролем")?;
    let pages = doc.pages();
    let count = u32::try_from(pages.len()).map_err(|_| "Слишком много страниц PDF")?;
    if number == 0 || number > count {
        return Err(format!("Страница {number} вне документа · всего {count}"));
    }
    let page = pages
        .get(number as usize - 1)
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
        sheet_mm: if proof { physical_sheet(page) } else { None },
        png,
        count,
        metadata,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proof_uses_physical_units_and_page_rotation() {
        let rect = Rect::new(-20., 15., 286., 411.);
        let [w, h] = physical_size(rect, 2., true).unwrap();
        assert!((w - 279.4).abs() < 0.001 && (h - 215.9).abs() < 0.001);
        assert_eq!(physical_size(rect, f64::NAN, false), None);
        assert_eq!(physical_size(rect, 0., false), None);
        assert_eq!(physical_size(Rect::ZERO, 1., true), None);
    }
}
