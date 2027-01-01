//! A self-contained diagram. Only text nodes contain user strings, never SVG markup or URLs to load.
use super::*;
mod content;
mod export;
pub(super) use export::Export;
mod images;
use content::Part;
use serde_json::json;
use std::fmt::Write as _;
use unicode_segmentation::UnicodeSegmentation;

const LARGE: &str = "Diagram too complex. Select fewer cards.";
const CHANGED: &str = "Canvas changed. Refresh desktop_canvas.";

#[derive(Clone, Copy)]
pub(super) struct Diagram {
    pub(super) selection: bool,
    png: bool,
    pub(super) save: bool,
    settings: Option<Export>,
    pub(super) images: bool,
}

impl Diagram {
    pub(super) fn error(lang: vault::UiLanguage, message: &'static str) -> &'static str {
        let ru = match message {
            images::MISSING => "Дождитесь загрузки картинок или скопируйте схему без изображений",
            CHANGED => "Холст изменился. Обновите его",
            LARGE => "Слишком большая схема. Выберите меньше карточек",
            _ => "Не удалось создать изображение схемы",
        };
        lang.text(ru, message)
    }

    pub(super) fn choices(
        lang: vault::UiLanguage,
    ) -> impl Iterator<Item = (Self, &'static str, &'static str)> {
        [
            (
                Self {
                    selection: true,
                    save: false,
                    settings: None,
                    png: true,
                    images: false,
                },
                "copySelectionPng",
                "exportSelectionPng",
                lang.text("Копировать выделение как PNG", "Copy selection as PNG"),
            ),
            (
                Self {
                    selection: true,
                    save: false,
                    settings: None,
                    png: false,
                    images: false,
                },
                "copySelectionSvg",
                "exportSelectionSvg",
                lang.text("Копировать выделение как SVG", "Copy selection as SVG"),
            ),
            (
                Self {
                    selection: true,
                    save: false,
                    settings: None,
                    png: true,
                    images: true,
                },
                "copySelectionPngWithImages",
                "exportSelectionPngWithImages",
                lang.text(
                    "Копировать выделение как PNG с изображениями",
                    "Copy selection as PNG with images",
                ),
            ),
            (
                Self {
                    selection: true,
                    save: false,
                    settings: None,
                    png: false,
                    images: true,
                },
                "copySelectionSvgWithImages",
                "exportSelectionSvgWithImages",
                lang.text(
                    "Копировать выделение как SVG с изображениями",
                    "Copy selection as SVG with images",
                ),
            ),
            (
                Self {
                    selection: false,
                    save: false,
                    settings: None,
                    png: true,
                    images: false,
                },
                "copyCanvasPng",
                "exportCanvasPng",
                lang.text("Копировать весь холст как PNG", "Copy entire canvas as PNG"),
            ),
            (
                Self {
                    selection: false,
                    save: false,
                    settings: None,
                    png: false,
                    images: false,
                },
                "copyCanvasSvg",
                "exportCanvasSvg",
                lang.text("Копировать весь холст как SVG", "Copy entire canvas as SVG"),
            ),
            (
                Self {
                    selection: false,
                    save: false,
                    settings: None,
                    png: true,
                    images: true,
                },
                "copyCanvasPngWithImages",
                "exportCanvasPngWithImages",
                lang.text(
                    "Копировать весь холст как PNG с изображениями",
                    "Copy entire canvas as PNG with images",
                ),
            ),
            (
                Self {
                    selection: false,
                    save: false,
                    settings: None,
                    png: false,
                    images: true,
                },
                "copyCanvasSvgWithImages",
                "exportCanvasSvgWithImages",
                lang.text(
                    "Копировать весь холст как SVG с изображениями",
                    "Copy entire canvas as SVG with images",
                ),
            ),
        ]
        .into_iter()
        .flat_map(move |(action, copy, key, label)| {
            let title = match (action.png, action.images) {
                (true, false) => "PNG…",
                (false, false) => "SVG…",
                (true, true) => lang.text("PNG с изображениями…", "PNG with images…"),
                (false, true) => lang.text("SVG с изображениями…", "SVG with images…"),
            };
            [
                (action, copy, label),
                (
                    Self {
                        save: true,
                        ..action
                    },
                    key,
                    title,
                ),
            ]
        })
    }

    pub(super) fn available(self, v: &View) -> bool {
        !v.diagram_pending()
            && !v.data.nodes.is_empty()
            && (!self.selection || v.selected_node.is_some())
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

// Limit output before XML expansion. Preserve grapheme boundaries even for a long unbroken URL.
fn lines(text: &str, columns: usize, rows: usize) -> Vec<String> {
    let mut result = Vec::new();
    let mut truncated = false;
    'outer: for line in text.lines() {
        let mut line = line.graphemes(true).peekable();
        loop {
            if result.len() == rows {
                truncated = true;
                break 'outer;
            }
            let mut chunk = String::new();
            for g in line.by_ref().take(columns) {
                if g.len() > 96 {
                    chunk.push('�');
                } else {
                    chunk.extend(g.chars().map(|c| {
                        if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') {
                            ' '
                        } else {
                            c
                        }
                    }));
                }
            }
            result.push(chunk);
            if line.peek().is_none() {
                break;
            }
        }
    }
    if truncated && let Some(s) = result.last_mut() {
        if let Some((i, _)) = s.grapheme_indices(true).next_back() {
            s.truncate(i);
        }
        s.push('…');
    }
    result
}

fn xy(p: Point<Pixels>) -> String {
    format!("{:.2},{:.2}", f32::from(p.x), f32::from(p.y))
}

pub(super) struct ImageScope {
    pub(super) token: String,
    content_id: [u8; 32],
    whole: bool,
    selected: bool,
}

impl ImageScope {
    pub(super) fn new(v: &View, cache: &pictures::Cache) -> Self {
        if v.images.is_empty() {
            return Self {
                token: String::new(),
                content_id: [0; 32],
                whole: false,
                selected: false,
            };
        }
        let mut selected = v.selection();
        if !selected.is_empty() && selected.len() <= 2048 {
            selected.extend(v.data.group_contents(&selected).unwrap_or_default());
        }
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        let mut total = 0;
        let mut all_ready = true;
        let mut count = 0;
        let mut ready = true;
        for (i, node) in v.data.nodes.iter().enumerate() {
            for part in content::layout(v, node, cache) {
                let record = match part {
                    Part::Text { y, line, bold } => json!([i, y, line, bold]),
                    Part::Picture {
                        path,
                        origin,
                        size,
                        fill,
                    } => {
                        let id = cache.board_image(path).map(|(image, _)| image.id.0);
                        total += 1;
                        all_ready &= id.is_some();
                        if selected.contains(&i) {
                            count += 1;
                            ready &= id.is_some();
                        }
                        json!([i, path, id, origin, size, fill])
                    }
                };
                hash.update(record.to_string().as_bytes());
            }
        }
        let content_id: [u8; 32] = hash.finalize().into();
        Self {
            token: mcp_session::digest_hex(
                &json!([super::mcp::traversal_token(v), content_id]).to_string(),
            ),
            content_id,
            whole: total > 0 && total <= 2048 && all_ready && v.data.nodes.len() <= 2048,
            selected: count > 0 && count <= 2048 && ready && selected.len() <= 2048,
        }
    }

    pub(super) fn allows(&self, action: Diagram) -> bool {
        !action.images
            || if action.selection {
                self.selected
            } else {
                self.whole
            }
    }
}

struct Drawing {
    frame: export::Frame,
    images: images::Images,
    scale: f32,
    svg: String,
    width: u32,
    height: u32,
    cards: usize,
    connections: usize,
}

impl Drawing {
    fn new(
        v: &View,
        action: Diagram,
        light: bool,
        cache: &pictures::Cache,
    ) -> Result<Self, &'static str> {
        let private = action.settings.is_some_and(|s| s.private);
        let board = &v.data;
        let selection = if action.selection {
            let first = board
                .nodes
                .get(v.selected_node.ok_or(CHANGED)?)
                .ok_or(CHANGED)?;
            Some(
                board
                    .selection_draft(&v.path, &first.id, &v.selection())
                    .ok_or(CHANGED)?,
            )
        } else {
            None
        };
        let nodes = board
            .nodes
            .iter()
            .enumerate()
            .filter(|(i, _)| selection.as_ref().is_none_or(|d| d.contains_node(*i)))
            .take(2049)
            .collect::<Vec<_>>();
        if nodes.len() > 2048 {
            return Err(LARGE);
        }
        let left = nodes.iter().map(|(_, n)| n.x).min().ok_or(CHANGED)?;
        let top = nodes.iter().map(|(_, n)| n.y).min().ok_or(CHANGED)?;
        let mut boxes = std::collections::HashMap::new();
        let (mut right, mut bottom) = (0_f32, 0_f32);
        let mut area = 0_f64;
        for &(i, n) in &nodes {
            let x = (i64::from(n.x) - i64::from(left)) as f32;
            let y = (i64::from(n.y) - i64::from(top)) as f32;
            right = right.max(x + n.width as f32);
            bottom = bottom.max(y + n.height as f32);
            area += n.width as f64 * n.height as f64;
            boxes.insert(
                i,
                Bounds::new(
                    point(px(x), px(y)),
                    size(px(n.width as f32), px(n.height as f32)),
                ),
            );
        }
        let (paper, card, fg, outline, wire) = if light {
            (0xf6f6f7u32, 0xffffffu32, 0x222228u32, 0xb7b7bf, 0x777780)
        } else {
            (0x1e1e20, 0x29292e, 0xeeeeef, 0x666671, 0x9999a4)
        };
        let (mut x0, mut y0) = (0_f32, 0_f32);
        let mut edges = String::new();
        let mut labels = String::new();
        let mut connections = 0;
        for edge in &board.edges {
            let (Some(a), Some(b)) = (
                boxes.get(&board.index[&edge.from_node]),
                boxes.get(&board.index[&edge.to_node]),
            ) else {
                continue;
            };
            connections += 1;
            if connections > 4096 {
                return Err(LARGE);
            }
            let curve = edge_curve(*a, *b, edge);
            for p in curve {
                x0 = x0.min(p.x.into());
                y0 = y0.min(p.y.into());
                right = right.max(p.x.into());
                bottom = bottom.max(p.y.into());
            }
            let [a, b, c, d] = curve;
            let tint = color(edge.color.as_deref(), wire);
            write!(edges,r##"<path fill="none" stroke="#{tint:06x}" stroke-width="2.5" d="M{} C{} {} {}" />"##,xy(a),xy(b),xy(c),xy(d)).unwrap();
            for (tail, head, end) in [(b, a, edge.from_end), (c, d, edge.to_end)] {
                if end != End::Arrow {
                    continue;
                }
                let delta = head - tail;
                let unit = delta * (1. / f32::from(delta.x).hypot(delta.y.into()).max(1.));
                let side = point(-unit.y, unit.x) * 5.;
                let base = head - unit * 12.;
                write!(
                    edges,
                    r##"<path fill="#{tint:06x}" d="M{} L{} {} Z"/>"##,
                    xy(head),
                    xy(base + side),
                    xy(base - side)
                )
                .unwrap();
            }
            if let Some(label) = edge.label.as_ref().filter(|s| !s.trim().is_empty()) {
                let p = cubic(curve, 0.5);
                let x = f32::from(p.x);
                let y = f32::from(p.y);
                let text = lines(label, 48, 1).pop().unwrap_or_default();
                let w = 16. + text.graphemes(true).count() as f32 * 9.;
                x0 = x0.min(x - w / 2.);
                right = right.max(x + w / 2.);
                if !private {
                    write!(labels,r##"<rect x="{}" y="{}" width="{w}" height="24" rx="5" fill="#{paper:06x}"/><text x="{x}" y="{}" text-anchor="middle" font-size="14">{}</text>"##,x-w/2.,y-12.,y+5.,escape(&text)).unwrap();
                }
            }
            if labels.len() + edges.len() > 2_000_000 {
                return Err(LARGE);
            }
        }
        let frame = export::Frame {
            width: right - x0 + 64.,
            height: bottom - y0 + 64.,
            area,
        };
        let mut origin = [x0 - 32., y0 - 32.];
        let mut visible = frame;
        if let Some(settings) = action.settings.filter(|s| s.viewport) {
            let [x, y, width, height] = settings.region(v)?;
            origin = [x - left as f32, y - top as f32];
            visible.width = width;
            visible.height = height;
        }
        let (w, h) = (visible.width, visible.height);
        let (width, height, scale) =
            visible.output(action.settings.map_or(0, |s| s.zoom), action.png)?;
        let mut svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{width}" height="{height}" viewBox="{} {} {w} {h}" font-family="sans-serif" font-size="16" fill="#{fg:06x}"><rect x="{}" y="{}" width="{w}" height="{h}" fill="#{paper:06x}"/>"##,
            origin[0], origin[1], origin[0], origin[1]
        );
        let mut images = images::Images::default();
        let mut tiles = 1024;
        for group in [true, false] {
            if !group {
                svg.push_str(&edges);
            }
            for &(i, n) in &nodes {
                if matches!(n.kind, Kind::Group { .. }) != group {
                    continue;
                }
                let b = boxes[&i];
                let (x, y) = (f32::from(b.origin.x), f32::from(b.origin.y));
                let (w, h) = (n.width, n.height);
                let tint = color(n.color.as_deref(), outline);
                write!(svg, r#"<g transform="translate({x} {y})">"#).unwrap();
                if !group {
                    write!(
                        svg,
                        r##"<rect width="{w}" height="{h}" rx="9" fill="#{card:06x}"/>"##
                    )
                    .unwrap();
                }
                let opacity = if group {
                    0.09
                } else if n.color.is_some() {
                    0.18
                } else {
                    0.
                };
                write!(svg,r##"<rect width="{w}" height="{h}" rx="9" fill="#{tint:06x}" fill-opacity="{opacity}" stroke="#{tint:06x}" stroke-width="2"/>"##).unwrap();
                let parts = if action.images {
                    content::layout(v, n, cache)
                } else {
                    Vec::new()
                };
                let has_content = !parts.is_empty();
                if has_content {
                    write!(svg,r#"<clipPath id="body{i}"><rect width="{w}" height="{h}" rx="9"/></clipPath><g clip-path="url(#body{i})">"#).unwrap();
                    for part in &parts {
                        match part {
                            Part::Picture { origin: [x, y], .. } => {
                                write!(svg, r#"<g transform="translate({x} {y})">"#).unwrap();
                                images.add(cache, n, part, svg.len(), &mut tiles)?;
                                svg.push_str("</g>");
                            }
                            Part::Text { y, line, bold } => {
                                if private {
                                    continue;
                                }
                                let weight = if *bold { 700 } else { 400 };
                                write!(svg,r#"<text x="14" y="{y}" xml:space="preserve" font-weight="{weight}">{}</text>"#,escape(line)).unwrap();
                            }
                        }
                    }
                    svg.push_str("</g>");
                    if group
                        && w >= 32
                        && h >= 28
                        && matches!(&n.kind, Kind::Group{label:Some(t),..} if !t.is_empty())
                    {
                        write!(svg,r##"<rect width="{w}" height="28" fill="#{card:06x}" fill-opacity="0.86"/>"##).unwrap();
                    }
                }
                let text = match &n.kind {
                    Kind::Group { label, .. } => label.as_deref().unwrap_or(""),
                    Kind::File { file, .. } => file.as_str(),
                    Kind::Link { url } => url.as_str(),
                    Kind::Text { text } => text.as_str(),
                };
                if !private && w >= 32 && h >= 28 && (!has_content || group) {
                    let rows = if group {
                        1
                    } else {
                        ((h - 8) / 21).min(100) as usize
                    };
                    let cols = ((w - 20) / 9).clamp(1, 180) as usize;
                    let weight = if group { 700 } else { 400 };
                    write!(svg,r#"<clipPath id="c{i}"><rect width="{w}" height="{h}"/></clipPath><g clip-path="url(#c{i})" font-weight="{weight}">"#).unwrap();
                    for (j, line) in lines(text, cols, rows).into_iter().enumerate() {
                        write!(
                            svg,
                            r#"<text x="10" y="{}" xml:space="preserve">{}</text>"#,
                            22 + j * 21,
                            escape(&line)
                        )
                        .unwrap();
                    }
                    svg.push_str("</g>");
                }
                svg.push_str("</g>");
                if svg.len() > 3_000_000 {
                    return Err(LARGE);
                }
            }
        }
        svg.push_str(&labels);
        if action.settings.is_some_and(|s| s.logo) {
            let k = (w / 130.).min(h / 40.).min(1. / scale);
            let x = origin[0] + 8. * k;
            let y = origin[1] + h - 32. * k;
            write!(svg,r##"<g transform="translate({x} {y}) scale({k})"><rect width="114" height="24" rx="6" fill="#48367c"/><text x="10" y="17" font-size="15" font-weight="700" fill="#ffffff">CheKakObs</text></g>"##).unwrap();
        }
        svg.push_str("</svg>");
        if action.images && images.paths.is_empty() {
            return Err(images::MISSING);
        }
        Ok(Self {
            frame,
            images,
            scale,
            svg,
            width,
            height,
            cards: nodes.len(),
            connections,
        })
    }
}

impl Drawing {
    fn png(&self) -> Result<Vec<u8>, &'static str> {
        use image::{
            ImageEncoder,
            codecs::png::{CompressionType, FilterType, PngEncoder},
        };
        use resvg::{tiny_skia, usvg};
        let options = usvg::Options {
            fontdb: crate::fonts::svg_fonts().clone(),
            image_href_resolver: usvg::ImageHrefResolver {
                resolve_data: Box::new(|mime, bytes, _| {
                    (mime == "image/png" && bytes.starts_with(b"\x89PNG\r\n\x1a\n"))
                        .then_some(usvg::ImageKind::PNG(bytes))
                }),
                resolve_string: Box::new(|_, _| None),
            },
            ..Default::default()
        };
        let tree =
            usvg::Tree::from_str(&self.svg, &options).map_err(|_| "Cannot render diagram")?;
        let mut pixels = tiny_skia::Pixmap::new(self.width, self.height).ok_or(LARGE)?;
        resvg::render(
            &tree,
            tiny_skia::Transform::identity(),
            &mut pixels.as_mut(),
        );
        let mut bytes = Vec::new();
        let encoder =
            PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, FilterType::Sub);
        encoder
            .write_image(
                pixels.data(),
                self.width,
                self.height,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|_| "PNG encoding failed")?;
        Ok(bytes)
    }
}

pub(super) struct Job {
    id: u64,
    status: std::cell::Cell<&'static str>,
}

impl View {
    pub(super) fn diagram_pending(&self) -> bool {
        self.diagram
            .as_ref()
            .is_some_and(|job| job.status.get() == "pending")
    }

    pub(super) fn diagram_status(&self) -> serde_json::Value {
        self.diagram
            .as_ref()
            .map(|job| json!({"id":job.id,"status":job.status.get()}))
            .unwrap_or_default()
    }
}

impl Desk {
    pub(in crate::board) fn render_diagram(
        &mut self,
        action: Diagram,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let v = self
            .board
            .as_mut()
            .filter(|v| {
                v.viewport_ready()
                    && v.external.is_none()
                    && action.available(v)
                    && !v.options_open
                    && !v.diagram_pending()
            })
            .ok_or(CHANGED)?;
        if !matches!(
            self.v.board_if_changed(&v.path, v.data.file_revision()),
            Ok(None)
        ) {
            return Err(CHANGED);
        }
        let light = self.appearance.light;
        let region = action
            .settings
            .filter(|s| s.viewport)
            .map(|s| s.region(v))
            .transpose()?;
        let mut drawing = Drawing::new(v, action, light, &self.pictures)?;
        let content_id = action
            .images
            .then(|| ImageScope::new(v, &self.pictures).content_id);
        let lang = self.appearance.language;
        let format = if action.png { "PNG" } else { "SVG" };
        let success = format!(
            "{} · {format} · {} × {}",
            if action.save {
                lang.text("Схема сохранена", "Diagram saved")
            } else {
                lang.text("Схема скопирована", "Diagram copied")
            },
            drawing.width,
            drawing.height
        );
        let mut reply = json!({"format":format,"selection":action.selection,
            "images":drawing.images.paths.len(),"nodes":drawing.cards,"edges":drawing.connections,"width":drawing.width,"height":drawing.height});
        if !action.save && !action.png && !action.images {
            if !matches!(
                self.v.board_if_changed(&v.path, v.data.file_revision()),
                Ok(None)
            ) {
                return Err(CHANGED);
            }
            cx.write_to_clipboard(ClipboardItem::new_string(drawing.svg));
            self.status = success;
            reply["copied"] = json!(true);
            cx.notify();
            return Ok(reply);
        }

        // Retain a unique job identity across pane switches. A detached task may only
        // publish into the original active view with the exact same selection and file.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let job = std::rc::Rc::new(Job {
            id,
            status: std::cell::Cell::new("pending"),
        });
        v.diagram = Some(job.clone());
        let generation = Arc::downgrade(&v.generation);
        let selection = v.selection();
        let revision = v.data.file_revision().to_owned();
        let path = v.path.clone();
        let session = Arc::downgrade(&self.vault_session);
        self.status = format!("{} {format}…", lang.text("Подготовка", "Preparing"));
        enum Output {
            Png(Vec<u8>),
            Svg(String),
        }
        let dialog = action.save.then(|| {
            let ext = if action.png { "png" } else { "svg" };
            let name = std::path::Path::new(&path)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| {
                    !s.is_empty()
                        && !s.contains(['/', '\\', ':'])
                        && !s.chars().any(char::is_control)
                })
                .unwrap_or("Canvas");
            let suffix = if action.selection { "-selection" } else { "" };
            rfd::AsyncFileDialog::new()
                .set_parent(w)
                .set_title(lang.text("Новый файл вне хранилища", "New file outside the vault"))
                .add_filter(format, &[ext])
                .set_file_name(format!("{name}{suffix}.{ext}"))
                .save_file()
        });
        cx.spawn(async move |this, cx| {
            let target = match dialog {
                Some(dialog) => dialog.await.map(|f| f.path().to_owned()),
                None => None,
            };
            let cancelled = action.save && target.is_none();
            let task = cx.background_executor().spawn(async move {
                if cancelled {
                    return Err("Cancelled");
                }
                if action.images {
                    drawing.svg =
                        std::mem::take(&mut drawing.images).embed(&drawing.svg, drawing.scale)?;
                }
                if action.png {
                    drawing.png().map(Output::Png)
                } else {
                    Ok(Output::Svg(drawing.svg))
                }
            });
            let result = task.await;
            let save = this.update(cx, |desk, cx| {
                let Some(v) = desk.board.as_ref().filter(|v| {
                    v.diagram
                        .as_ref()
                        .is_some_and(|active| std::rc::Rc::ptr_eq(active, &job))
                }) else {
                    job.status.set("cancelled");
                    return None;
                };
                let current = !cancelled
                    && generation.ptr_eq(&Arc::downgrade(&v.generation))
                    && session.ptr_eq(&Arc::downgrade(&desk.vault_session))
                    && region.is_none_or(|r| action.settings.and_then(|s|s.region(v).ok())==Some(r))
                    && v.path == path
                    && v.data.file_revision() == revision
                    && v.external.is_none()
                    && v.viewport_ready()
                    && !v.options_open
                    && desk.workspace.canvas
                    && desk.appearance.light == light
                    && content_id
                        .as_ref()
                        .is_none_or(|id| ImageScope::new(v, &desk.pictures).content_id == *id)
                    && (!action.selection || v.selection() == selection)
                    && desk.review.is_none()
                    && desk.move_progress.is_none()
                    && matches!(desk.v.board_if_changed(&path, &revision), Ok(None));
                job.status.set("cancelled");
                desk.status = match result {
                    _ if cancelled => lang.text("Сохранение отменено", "Save cancelled").into(),
                    _ if !current => lang
                        .text(
                            "Операция отменена. Холст, изображения или выделение изменились",
                            "Operation cancelled. Canvas, images or selection changed",
                        )
                        .into(),
                    Ok(output) => {
                        if let Some(target) = target {
                            job.status.set("pending");
                            let bytes = match output {
                                Output::Png(bytes) => bytes,
                                Output::Svg(svg) => svg.into_bytes(),
                            };
                            return Some((desk.v.clone(),target,bytes));
                        }
                        let item = match output {
                            Output::Png(bytes) => ClipboardItem::new_image(
                                &gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes),
                            ),
                            Output::Svg(svg) => ClipboardItem::new_string(svg),
                        };
                        cx.write_to_clipboard(item);
                        job.status.set("copied");
                        success.clone()
                    }
                    Err(message) => {
                        job.status.set("failed");
                        Diagram::error(lang, message).to_owned()
                    }
                };
                cx.notify();
                None
            });
            let Ok(Some((vault, target, bytes))) = save else { return };
            let saved = cx.background_executor().spawn(async move {
                vault.export_canvas_image(&path, &revision, &target, action.png, &bytes)
            }).await;
            job.status.set(if saved.is_ok() { "saved" } else { "failed" });
            let _ = this.update(cx, |desk, cx| {
                if desk.board.as_ref().and_then(|v| v.diagram.as_ref())
                    .is_some_and(|active| std::rc::Rc::ptr_eq(active, &job))
                {
                    desk.status = match saved {
                        Ok(()) => success,
                        Err(_) => lang.text(
                            "Не удалось сохранить схему. Проверьте версию холста и выберите новое имя вне хранилища",
                            "Could not save diagram. Check canvas revision and choose a new name outside the vault",
                        ).into(),
                    };
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        reply["jobId"] = json!(id);
        reply["pending"] = json!(true);
        Ok(reply)
    }
}
