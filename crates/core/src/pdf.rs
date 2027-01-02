//! Local PDF links and bounded, read-only snapshots. Page numbers start at one.
use super::*;

mod link;
pub use link::{PdfLink, PdfListPosition, PdfRegion, PdfSidebarState, PdfTextSelection};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfTarget {
    pub path: String,
    pub page: u32,
    pub height: Option<u32>,
    pub width: Option<u32>,
    // Keep the original page when the reader moves to another page.
    pub area: Option<(u32, [i64; 4])>,
    pub selection: Option<(u32, [u32; 4])>,
    pub annotation: Option<(u32, String)>,
    pub color: Option<u32>,
}
impl PdfTarget {
    pub fn new(path: String) -> Self {
        Self {
            path,
            page: 1,
            height: None,
            width: None,
            area: None,
            selection: None,
            annotation: None,
            color: None,
        }
    }
    pub fn fragment(mut self, fragment: &str) -> Result<Self> {
        let mut page = false;
        let mut rect = None;
        let mut selection = None;
        let mut annotation = None;
        for part in fragment
            .trim_start_matches('#')
            .split('&')
            .filter(|s| !s.is_empty())
        {
            let Some((key, value)) = part.split_once('=') else {
                return Err("Неизвестный фрагмент PDF".into());
            };
            match key {
                "page" if !page => {
                    self.page = value
                        .parse()
                        .ok()
                        .filter(|n: &u32| *n > 0)
                        .ok_or("Нумерация страниц PDF начинается с 1")?;
                    page = true
                }
                "height" if self.height.is_none() => {
                    self.height = Some(
                        value
                            .parse()
                            .ok()
                            .filter(|n| (1..=8192).contains(n))
                            .ok_or("Высота PDF должна быть от 1 до 8192")?,
                    )
                }
                "width" if self.width.is_none() => {
                    self.width = Some(
                        value
                            .parse()
                            .ok()
                            .filter(|n| (1..=8192).contains(n))
                            .ok_or("Ширина PDF должна быть от 1 до 8192")?,
                    );
                }
                "rect" if rect.is_none() => {
                    let decoded = percent_encoding::percent_decode_str(value)
                        .decode_utf8()
                        .map_err(|_| "Неверная область PDF")?;
                    let mut fields = decoded.split(',');
                    let mut coords = [0i64; 4];
                    for n in &mut coords {
                        let value = fields
                            .next()
                            .and_then(|v| v.trim().parse::<f64>().ok())
                            .filter(|v| v.is_finite() && v.abs() <= 1e9)
                            .ok_or("Неверная координата PDF")?;
                        *n = (value * 1000.).round() as i64;
                    }
                    if fields.next().is_some() || coords[0] >= coords[2] || coords[1] >= coords[3] {
                        return Err("Неверная область PDF".into());
                    }
                    rect = Some(coords);
                }
                "selection" if selection.is_none() => {
                    let decoded = percent_encoding::percent_decode_str(value)
                        .decode_utf8()
                        .map_err(|_| "Неверное выделение PDF")?;
                    let mut fields = decoded.split(',');
                    let mut points = [0u32; 4];
                    for n in &mut points {
                        *n = fields
                            .next()
                            .and_then(|v| v.trim().parse::<u32>().ok())
                            .ok_or("Неверное выделение PDF")?;
                    }
                    if fields.next().is_some() || points[..2] >= points[2..] {
                        return Err("Неверные границы выделения PDF".into());
                    }
                    selection = Some(points);
                }
                "annotation" if annotation.is_none() => {
                    let id = percent_encoding::percent_decode_str(value)
                        .decode_utf8()
                        .map_err(|_| "Неверный номер аннотации PDF")?;
                    if id.is_empty() || id.len() > 128 || id.chars().any(char::is_control) {
                        return Err("Неверный номер аннотации PDF".into());
                    }
                    annotation = Some(id.into_owned());
                }
                "color" => self.color = highlight_color(value),
                _ => return Err(format!("Неизвестный параметр PDF · {key}")),
            }
        }
        if let Some(id) = annotation {
            self.annotation = Some((self.page, id));
        }
        if let Some(points) = selection {
            self.selection = Some((self.page, points));
        }
        if let Some(coords) = rect {
            self.area = Some((self.page, coords));
        }
        Ok(self)
    }
    pub fn annotation(&self) -> Option<&str> {
        self.annotation
            .as_ref()
            .filter(|(p, _)| *p == self.page)
            .map(|(_, id)| id.as_str())
    }
    pub fn needs_geometry(&self) -> bool {
        self.area().is_some() || self.annotation().is_some()
    }
    pub fn selection(&self) -> Option<[u32; 4]> {
        let (page, points) = self.selection?;
        (page == self.page).then_some(points)
    }
    pub fn area(&self) -> Option<[f64; 4]> {
        let (page, rect) = self.area?;
        (page == self.page).then(|| rect.map(|n| n as f64 / 1000.))
    }
}
// PDF++ permits user-defined color names. Unknown names retain the default.
fn highlight_color(value: &str) -> Option<u32> {
    if value.len() > 96 {
        return None;
    }
    let decoded = percent_encoding::percent_decode_str(value)
        .decode_utf8()
        .ok()?;
    let name = decoded.trim().to_ascii_lowercase();
    Some(match name.as_str() {
        "yellow" => 0xffdc38,
        "red" => 0xff4848,
        "green" => 0x51cb68,
        "blue" => 0x4698ff,
        "orange" => 0xff982e,
        "pink" => 0xff70bc,
        "purple" | "violet" => 0xb675ff,
        "cyan" | "aqua" => 0x35dbe5,
        "gray" | "grey" => 0x969696,
        "magenta" => 0xee54ee,
        _ => {
            let hex = name.strip_prefix('#').unwrap_or(&name);
            if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return u32::from_str_radix(hex, 16).ok();
            }
            let rgb = name
                .strip_prefix("rgb(")
                .and_then(|v| v.strip_suffix(')'))
                .unwrap_or(&name);
            let mut fields = rgb.split(',');
            let mut color = 0;
            for _ in 0..3 {
                color = (color << 8) | u32::from(fields.next()?.trim().parse::<u8>().ok()?);
            }
            if fields.next().is_some() {
                return None;
            }
            color
        }
    })
}
impl Vault {
    /// Resolve a standalone embed using the same link parser as reading mode.
    pub fn pdf_embed_at(
        &self,
        from: &str,
        raw: &str,
        span: &std::ops::Range<usize>,
        row: Option<&crate::MarkdownRow>,
    ) -> Option<Result<PdfTarget>> {
        match row {
            Some(row) if row.contains_span(span) => {
                self.pdf_embed(from, &crate::references::logical(raw))
            }
            Some(_) => None,
            None => self.pdf_embed(from, raw),
        }
    }

    pub fn pdf_embed(&self, from: &str, raw: &str) -> Option<Result<PdfTarget>> {
        let source = raw.trim().strip_prefix('!')?;
        let (span, _, target) = graph::visible_links(source, source).next()?;
        if span != (0..source.len()) {
            return None;
        }
        self.pdf_target(from, target)
    }
    pub fn pdf_target(&self, from: &str, link: &str) -> Option<Result<PdfTarget>> {
        let dest = crate::references::address(link).trim();
        let (name, fragment) = dest.split_once('#').unwrap_or((dest, ""));
        if !percent_encoding::percent_decode_str(name)
            .decode_utf8()
            .ok()?
            .to_ascii_lowercase()
            .ends_with(".pdf")
            || name.contains(':')
        {
            return None;
        }
        Some(
            self.attachment_target(from, name)
                .unwrap_or_else(|| Err(format!("PDF недоступен · {name}")))
                .and_then(|path| PdfTarget::new(path).fragment(fragment)),
        )
    }
    pub fn pdf_stamp(&self, path: &str) -> Option<(u64, std::time::SystemTime)> {
        if self.local_media(path) != Some(LocalMedia::Pdf) {
            return None;
        }
        let m = self.search_attachment(path).ok()?.metadata().ok()?;
        Some((m.len(), m.modified().ok()?))
    }
    pub fn pdf_bytes(&self, path: &str) -> Result<Vec<u8>> {
        const LIMIT: u64 = 64 << 20;
        let before = self.pdf_stamp(path).ok_or("PDF недоступен")?;
        if before.0 > LIMIT {
            return Err("PDF больше 64 МиБ".into());
        }
        let file_path = self.search_attachment(path)?;
        let bytes = access::read_stable_bytes(
            &file_path,
            self.open_move_input(&file_path)?,
            LIMIT,
            "PDF больше 64 МиБ",
        )?;
        if bytes.len() as u64 != before.0 || self.pdf_stamp(path) != Some(before) {
            return Err("Документ изменился при чтении".into());
        }
        if !bytes.starts_with(b"%PDF-") {
            return Err("Неверный заголовок PDF".into());
        }
        Ok(bytes)
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct PdfAnnotation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_page: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_view: Option<crate::PdfDestination>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    pub id: String,
    pub bounds: [f32; 4],
    pub lines: Vec<[f32; 4]>,
    pub color: Option<u32>,
}

impl PdfAnnotation {
    pub fn is_direct(&self) -> bool {
        self.id.starts_with("direct-")
    }

    pub fn link_fragment(&self, page: u32, geometry: Option<PdfGeometry>) -> Option<String> {
        if self.is_direct() {
            geometry?.bounds_fragment(page, self.bounds.map(f64::from))
        } else {
            Some(format!("#page={page}&annotation={}", self.id))
        }
    }
}

/// PDF default user space to fractions of the rotated visible page.
/// Compute this only in the bounded worker, from the exact raster snapshot.
#[derive(Clone, Copy, Debug)]
pub struct PdfGeometry(pub [f64; 6]);
impl PdfGeometry {
    pub fn read(bytes: Vec<u8>, number: u32, count: u32) -> Option<(Self, Vec<PdfAnnotation>)> {
        let doc = hayro_interpret::hayro_syntax::Pdf::new(bytes).ok()?;
        Self::from_document(&doc, number, count)
    }
    pub fn from_document(
        doc: &hayro_interpret::hayro_syntax::Pdf,
        number: u32,
        count: u32,
    ) -> Option<(Self, Vec<PdfAnnotation>)> {
        use hayro_interpret::{TransformExt, kurbo::Affine};
        let pages = doc.pages();
        if pages.len() != count as usize {
            return None;
        }
        let page = pages.get(number.checked_sub(1)? as usize)?;
        let (w, h) = page.render_dimensions();
        let transform = Affine::scale_non_uniform(1. / f64::from(w), 1. / f64::from(h))
            * page.initial_transform(true).to_kurbo();
        if !transform.is_finite() || !transform.inverse().is_finite() {
            return None;
        }
        let geometry = Self(transform.as_coeffs());
        use hayro_interpret::hayro_syntax::object::{Array, Dict, MaybeRef, Object};
        let mut marks = Vec::new();
        let mut line_budget = 2048usize;
        let mut comment_bytes = 64 * 1024usize;
        let mut seen = std::collections::HashSet::new();
        // Resolve only local page destinations. Never dispatch document actions.
        let destinations = std::cell::LazyCell::new(|| {
            let root = doc.xref().get::<Dict>(doc.xref().root_id())?;
            let index = crate::pdf_outline::Destinations::new(doc, &root).ok()?;
            Some((root, index))
        });
        if let Some(list) = page.raw().get::<Array>("Annots") {
            for (slot, item) in list.raw_iter().take(2048).enumerate() {
                let (dict, name) = if let Some(id) = item.as_obj_ref() {
                    if !seen.insert(id) {
                        continue;
                    }
                    let Some(dict) = page.xref().get::<Dict>(id.into()) else {
                        continue;
                    };
                    let name = if id.gen_number == 0 {
                        format!("{}R", id.obj_number)
                    } else {
                        format!("{}R{}", id.obj_number, id.gen_number)
                    };
                    (dict, name)
                } else if let MaybeRef::NotRef(Object::Dict(dict)) = item {
                    // This slot is only meaningful in this page snapshot. Never
                    // export it as a persistent PDF object reference.
                    (dict, format!("direct-{number}-{slot}"))
                } else {
                    continue;
                };
                if dict.get::<i32>("F").unwrap_or(0) & (1 | 2 | 32) != 0 {
                    continue;
                }
                let Some(rect) = dict.get::<Array>("Rect") else {
                    continue;
                };
                let coords = rect
                    .iter::<f32>()
                    .take(5)
                    .map(f64::from)
                    .collect::<Vec<_>>();
                let Ok(coords): std::result::Result<[f64; 4], _> = coords.try_into() else {
                    continue;
                };
                if !coords.iter().all(|v| v.is_finite()) {
                    continue;
                }
                let Some(bounds) = geometry.project(coords) else {
                    continue;
                };
                // QuadPoints order varies between PDF producers. For each
                // group of four vertices project its axis-aligned envelope.
                let mut lines = Vec::new();
                if line_budget > 0
                    && let Some(points) = dict.get::<Array>("QuadPoints")
                {
                    let limit = line_budget.min(256) * 8;
                    let values = points.iter::<f32>().take(limit + 1).collect::<Vec<_>>();
                    if values.len() <= limit
                        && values.len() % 8 == 0
                        && values.iter().all(|n| n.is_finite())
                    {
                        for group in values.as_chunks::<8>().0 {
                            let mut rect = [
                                f64::INFINITY,
                                f64::INFINITY,
                                f64::NEG_INFINITY,
                                f64::NEG_INFINITY,
                            ];
                            for xy in group.as_chunks::<2>().0 {
                                for axis in 0..2 {
                                    rect[axis] = rect[axis].min(xy[axis] as f64);
                                    rect[axis + 2] = rect[axis + 2].max(xy[axis] as f64);
                                }
                            }
                            if let Some([l, t, r, b]) = geometry.project(rect) {
                                let line = [
                                    l.max(bounds[0]),
                                    t.max(bounds[1]),
                                    r.min(bounds[2]),
                                    b.min(bounds[3]),
                                ];
                                if line[0] < line[2] && line[1] < line[3] {
                                    lines.push(line);
                                }
                            }
                        }
                        line_budget -= lines.len();
                    }
                }
                let color = dict.get::<Array>("C").and_then(|a| {
                    let parts = a.iter::<f32>().take(5).collect::<Vec<_>>();
                    if !parts.iter().all(|n| (0.0..=1.0).contains(n)) {
                        return None;
                    }
                    let [r, g, b] = match parts.as_slice() {
                        [gray] => [*gray; 3],
                        [r, g, b] => [*r, *g, *b],
                        _ => return None,
                    };
                    let channel = |v: f32| (v * 255.).round() as u32;
                    Some((channel(r) << 16) | (channel(g) << 8) | channel(b))
                });
                use hayro_interpret::hayro_syntax::object::{Name, String as PdfString};
                let subtype = dict.get::<Name>("Subtype");
                let kind = subtype.as_ref().map(|s| s.as_str()).filter(|s| {
                    matches!(
                        *s,
                        "Text"
                            | "FreeText"
                            | "Highlight"
                            | "Underline"
                            | "StrikeOut"
                            | "Squiggly"
                            | "Ink"
                            | "Square"
                            | "Circle"
                            | "Line"
                            | "Stamp"
                            | "Caret"
                            | "Polygon"
                            | "PolyLine"
                            | "Link"
                            | "Widget"
                            | "Popup"
                            | "FileAttachment"
                    )
                });
                // A plain preview of markup only. Never inspect form values, rich text,
                // attachment payloads or external addresses.
                let comment = if comment_bytes > 0
                    && kind.is_some()
                    && !matches!(kind, Some("Link" | "Widget" | "Popup" | "FileAttachment"))
                {
                    dict.get::<PdfString>("Contents")
                        .map(|s| crate::pdf_outline::plain_text(&s))
                        .filter(|s| !s.is_empty() && s.len() <= comment_bytes)
                } else {
                    None
                };
                comment_bytes -= comment.as_ref().map_or(0, String::len);
                let destination = if kind == Some("Link") {
                    destinations
                        .as_ref()
                        .and_then(|(root, index)| index.page(root, &dict))
                } else {
                    None
                };
                marks.push(PdfAnnotation {
                    kind: kind.map(str::to_owned),
                    target_page: destination.map(|d| d.0),
                    target_view: destination.and_then(|d| d.1),
                    comment,
                    id: name,
                    lines,
                    bounds,
                    color,
                });
            }
        }
        Some((geometry, marks))
    }
    pub fn project(self, rect: [f64; 4]) -> Option<[f32; 4]> {
        use hayro_interpret::kurbo::{Affine, Rect};
        let [l, b, r, t] = rect;
        let area = Affine::new(self.0).transform_rect_bbox(Rect::new(l, b, r, t));
        let [x, y, u, v] = [area.x0, area.y0, area.x1, area.y1].map(|n| n.clamp(0., 1.) as f32);
        (x < u && y < v).then_some([x, y, u, v])
    }
    pub fn region_fragment(self, page: u32, rect: [u16; 4]) -> Option<String> {
        self.bounds_fragment(page, rect.map(|n| f64::from(n) / 65535.))
    }
    fn bounds_fragment(self, page: u32, [l, t, r, b]: [f64; 4]) -> Option<String> {
        use hayro_interpret::kurbo::{Affine, Rect};
        let area = Affine::new(self.0)
            .inverse()
            .transform_rect_bbox(Rect::new(l, t, r, b));
        let fragment = format!(
            "#page={page}&rect={:.3},{:.3},{:.3},{:.3}",
            area.x0, area.y0, area.x1, area.y1
        );
        PdfTarget::new(String::new()).fragment(&fragment).ok()?;
        Some(fragment)
    }
}
