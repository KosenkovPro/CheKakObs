//! Rasterize catalog icons and validated, normalized inline SVG only.
//! External image and data resolvers stay disabled for both sources.
use super::*;
use resvg::{tiny_skia, usvg};
use std::cell::RefCell;
use std::collections::VecDeque;
use vault::theme_colors::CalloutIcon;

const SIDE: u32 = 72;
type Entry = ((CalloutIcon, [u8; 3]), Arc<RenderImage>);
thread_local! {
    static CACHE:RefCell<VecDeque<Entry>>=const{RefCell::new(VecDeque::new())};
}

pub(crate) fn image_for(icon: &CalloutIcon, color: Rgba) -> Option<Arc<RenderImage>> {
    let rgb = [color.r, color.g, color.b].map(|c| (c * 255.).round() as u8);
    let key = (icon.clone(), rgb);
    CACHE.with_borrow_mut(|cache| {
        if let Some(i) = cache.iter().position(|(id, _)| *id == key) {
            let item = cache.remove(i)?;
            let image = item.1.clone();
            cache.push_front(item);
            return Some(image);
        }
        let [r, g, b] = rgb;
        let svg = icon
            .svg()
            .replace("currentColor", &format!("#{r:02x}{g:02x}{b:02x}"));
        let options = usvg::Options {
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|_, _, _| None),
                resolve_string: Box::new(|_, _| None),
            },
            ..Default::default()
        };
        let tree = usvg::Tree::from_str(&svg, &options).ok()?;
        let mut pixels = tiny_skia::Pixmap::new(SIDE, SIDE)?;
        let scale = SIDE as f32 / 24.;
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut pixels.as_mut(),
        );
        let mut bytes = pixels.take();
        for p in bytes.as_chunks_mut::<4>().0 {
            gpui::swap_rgba_pa_to_bgra(p)
        }
        let buf = image::RgbaImage::from_raw(SIDE, SIDE, bytes)?;
        let image = Arc::new(RenderImage::new([image::Frame::new(buf)]));
        cache.push_front((key, image.clone()));
        cache.truncate(128);
        Some(image)
    })
}

pub(crate) fn sample(icon: CalloutIcon, color: Rgba, size: f32) -> Div {
    let slot = div().flex_none().size(px(size));
    match image_for(&icon, color) {
        Some(image) => slot.child(img(image).size_full()),
        None => slot.text_color(color).child("•"),
    }
}

pub(crate) fn element(c: &vault::Callout, light: bool, color: Rgba, em: f32) -> Div {
    sample(
        colors::callout_icon(light, &c.identifier, c.kind),
        color,
        em * 1.1,
    )
}
