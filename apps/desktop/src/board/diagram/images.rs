//! Copy only the rendered first frame, never source bytes, EXIF or an SVG document.
use super::*;
use base64::prelude::*;
use image::ImageEncoder;
use std::collections::BTreeSet;

pub(super) const MISSING: &str = "Wait for local images or copy the diagram without images.";
const MAX_PIXELS: u64 = 12_000_000;
const MAX_BYTES: usize = 24 << 20;

struct Placement {
    offset: usize,
    index: usize,
    source: Arc<RenderImage>,
    size: [u32; 2],
    natural: [u32; 2],
    style: &'static str,
}

#[derive(Default)]
pub(super) struct Images {
    pending: Vec<Placement>,
    pub(super) paths: BTreeSet<String>,
}

impl Images {
    pub(super) fn add(
        &mut self,
        cache: &pictures::Cache,
        node: &Node,
        part: &content::Part<'_>,
        offset: usize,
        tiles: &mut usize,
    ) -> Result<(), &'static str> {
        let content::Part::Picture {
            path, size, fill, ..
        } = *part
        else {
            return Err(MISSING);
        };
        let (source, natural) = cache.board_image(path).ok_or(MISSING)?;
        let index = self.pending.len();
        if index >= 2048 {
            return Err(LARGE);
        }
        let style = match &node.kind {
            Kind::Group {
                background_style, ..
            } => match background_style.as_deref() {
                Some("ratio") => "ratio",
                Some("repeat")
                    if tile_grid(
                        gpui::size(px(size[0] as f32), px(size[1] as f32)),
                        natural,
                        1.,
                    )
                    .is_some_and(|(cols, rows, _)| {
                        if cols * rows > *tiles {
                            return false;
                        }
                        *tiles -= cols * rows;
                        true
                    }) =>
                {
                    "repeat"
                }
                _ => "cover",
            },
            _ if fill => "fill",
            _ => "ratio",
        };
        self.paths.insert(path.to_owned());
        self.pending.push(Placement {
            offset,
            index,
            source,
            size,
            natural,
            style,
        });
        Ok(())
    }

    pub(super) fn embed(self, svg: &str, scale: f32) -> Result<String, &'static str> {
        let mut output = String::with_capacity(svg.len());
        let mut cursor = 0;
        let mut budget = MAX_PIXELS;
        for placement in self.pending {
            output.push_str(&svg[cursor..placement.offset]);
            placement.write(&mut output, scale, &mut budget)?;
            if output.len() > MAX_BYTES {
                return Err(LARGE);
            }
            cursor = placement.offset;
        }
        output.push_str(&svg[cursor..]);
        if output.len() > MAX_BYTES {
            return Err(LARGE);
        }
        Ok(output)
    }
}

impl Placement {
    fn write(&self, out: &mut String, scale: f32, budget: &mut u64) -> Result<(), &'static str> {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        let pixels = self.source.as_bytes(0).ok_or(MISSING)?;
        let source_size = self.source.size(0);
        let (sw, sh) = (source_size.width.0 as usize, source_size.height.0 as usize);
        if sw == 0 || sh == 0 || sw > 8192 || sh > 8192 || pixels.len() != sw * sh * 4 {
            return Err(MISSING);
        }
        let [w, h] = self.size.map(|v| v as f32);
        let [nw, nh] = self.natural.map(|v| v as f32);
        if nw < 1. || nh < 1. || w < 1. || h < 1. {
            return Err(MISSING);
        }
        let factor = match self.style {
            "ratio" => (w / nw).min(h / nh),
            "repeat" => 1.,
            _ => (w / nw).max(h / nh),
        };
        let (iw, ih) = if self.style == "fill" {
            (w, h)
        } else {
            (nw * factor, nh * factor)
        };
        let (dx, dy) = ((w - iw) / 2., (h - ih) / 2.);
        let [rw, rh] = [w, h].map(|v| (v * scale).ceil().max(1.) as u32);
        *budget = budget
            .checked_sub(u64::from(rw) * u64::from(rh))
            .ok_or(LARGE)?;
        let mut rgba = vec![0u8; rw as usize * rh as usize * 4];
        // Clip cover and tile layouts into the visible rectangle before embedding.
        // Never ship the cropped margins or RGB values hidden behind zero alpha.
        let axis = |span: f32, count: u32, start: f32, length: f32, source: usize| {
            (0..count)
                .map(|pos| {
                    let coord = (pos as f32 + 0.5) * span / count as f32;
                    let rel = if self.style == "repeat" {
                        (coord / length).fract()
                    } else {
                        (coord - start) / length
                    };
                    if !(0.0..1.0).contains(&rel) {
                        return None;
                    }
                    let f = (rel * source as f32 - 0.5).clamp(0., (source - 1) as f32);
                    let first = f.floor() as usize;
                    Some((first, (first + 1).min(source - 1), f.fract()))
                })
                .collect::<Vec<_>>()
        };
        let xs = axis(w, rw, dx, iw, sw);
        let ys = axis(h, rh, dy, ih, sh);
        // Interpolate premultiplied samples, then emit straight RGBA for PNG.
        for (y, &row) in ys.iter().enumerate() {
            let Some((y0, y1, ty)) = row else { continue };
            for (x, &column) in xs.iter().enumerate() {
                let Some((x0, x1, tx)) = column else { continue };
                let mut channels = [0_f32; 4];
                for (sx, sy, weight) in [
                    (x0, y0, (1. - tx) * (1. - ty)),
                    (x1, y0, tx * (1. - ty)),
                    (x0, y1, (1. - tx) * ty),
                    (x1, y1, tx * ty),
                ] {
                    let i = (sy * sw + sx) * 4;
                    let alpha = pixels[i + 3] as f32 * weight;
                    channels[0] += pixels[i + 2] as f32 * alpha;
                    channels[1] += pixels[i + 1] as f32 * alpha;
                    channels[2] += pixels[i] as f32 * alpha;
                    channels[3] += alpha;
                }
                let [r, g, b, a] = channels;
                if a >= 0.5 {
                    let to = (y * rw as usize + x) * 4;
                    rgba[to..to + 4].copy_from_slice(&[
                        (r / a).round() as u8,
                        (g / a).round() as u8,
                        (b / a).round() as u8,
                        a.round() as u8,
                    ]);
                }
            }
        }
        let mut data = Vec::new();
        PngEncoder::new_with_quality(&mut data, CompressionType::Fast, FilterType::Sub)
            .write_image(&rgba, rw, rh, image::ExtendedColorType::Rgba8)
            .map_err(|_| MISSING)?;
        let id = self.index;
        write!(out,r##"<clipPath id="pic{id}"><rect width="{w}" height="{h}" rx="9"/></clipPath><image width="{w}" height="{h}" preserveAspectRatio="none" clip-path="url(#pic{id})" xlink:href="data:image/png;base64,"##).unwrap();
        BASE64_STANDARD.encode_string(data, out);
        out.push_str("\"/>");
        Ok(())
    }
}
