//! Render geometry and captions from the saved Canvas. Never load a card target or group background.
use super::*;
use image::{Frame, RgbaImage};
use resvg::tiny_skia::{Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};
use serde_json::json;

const WIDTH: u32 = 840;
const HEIGHT: u32 = 480;

pub(crate) struct Overview {
    pub summary: serde_json::Value,
    pub revision: String,
    pub nodes: Vec<Region>,
    pub edges: Vec<Connection>,
}

pub(crate) struct Region {
    pub id: String,
    pub kind: &'static str,
    pub caption: String,
    label: Option<String>,
    pub area: Bounds<Pixels>,
    original: [i64; 4],
}

impl Region {
    pub fn record(&self, index: usize) -> serde_json::Value {
        json!({"index":index, "nodeId":self.id, "kind":self.kind, "caption":self.caption,"renderedLabel":self.label,
            "rect":self.original, "imageRect":[f32::from(self.area.origin.x),f32::from(self.area.origin.y),
                f32::from(self.area.size.width),f32::from(self.area.size.height)]})
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hit {
    Node(usize),
    Edge(usize),
}

pub(crate) struct Connection {
    pub id: String,
    pub caption: String,
    pub from: usize,
    pub to: usize,
    ends: [&'static str; 2],
    curve: [Point<Pixels>; 4],
    label: Option<(String, Rect)>,
}

impl Connection {
    fn contains(&self, p: Point<Pixels>, radius: f32) -> bool {
        let x = f32::from(p.x);
        let y = f32::from(p.y);
        if let Some((_, r)) = &self.label
            && (r.left()..=r.right()).contains(&x)
            && (r.top()..=r.bottom()).contains(&y)
        {
            return true;
        }
        if self.curve.iter().all(|q| q.x < px(x - radius))
            || self.curve.iter().all(|q| q.x > px(x + radius))
            || self.curve.iter().all(|q| q.y < px(y - radius))
            || self.curve.iter().all(|q| q.y > px(y + radius))
        {
            return false;
        }
        let mut a = self.curve[0];
        let count = curve_steps(self.curve);
        let dot = |u: Point<Pixels>, v: Point<Pixels>| {
            f32::from(u.x) * f32::from(v.x) + f32::from(u.y) * f32::from(v.y)
        };
        for i in 1..=count {
            let b = cubic(self.curve, i as f32 / count as f32);
            let d = b - a;
            let t = (dot(p - a, d) / dot(d, d).max(0.0001)).clamp(0., 1.);
            let delta = p - (a + d * t);
            if dot(delta, delta) <= radius * radius {
                return true;
            }
            a = b;
        }
        false
    }
}

impl Overview {
    pub fn edge_record(&self, i: usize) -> serde_json::Value {
        let edge = &self.edges[i];
        json!({"index":i,"edgeId":edge.id,"caption":edge.caption,
            "fromNode":self.nodes[edge.from].id,"toNode":self.nodes[edge.to].id,
            "fromEnd":edge.ends[0],"toEnd":edge.ends[1],
            "imageCurve":edge.curve.map(|p| [f32::from(p.x),f32::from(p.y)]),
            "renderedLabel":edge.label.as_ref().map(|(s,_)|s),
            "imageLabelRect":edge.label.as_ref().map(|(_,r)|[r.left(),r.top(),r.width(),r.height()])})
    }

    pub fn hits(
        &self,
        image: Bounds<Pixels>,
        pointer: Point<Pixels>,
    ) -> impl Iterator<Item = Hit> + '_ {
        let local = pointer - image.origin;
        let x = f32::from(local.x) * WIDTH as f32 / f32::from(image.size.width).max(1.);
        let y = f32::from(local.y) * HEIGHT as f32 / f32::from(image.size.height).max(1.);
        // Reverse the exact painting order, including group backgrounds.
        let p = point(px(x), px(y));
        let radius = (4. * WIDTH as f32 / f32::from(image.size.width).max(1.)).clamp(3., 16.);
        let nodes = move |group| {
            self.nodes
                .iter()
                .enumerate()
                .rev()
                .filter_map(move |(i, n)| {
                    ((n.kind == "group") == group && n.area.contains(&p)).then_some(Hit::Node(i))
                })
        };
        nodes(false)
            .chain(
                self.edges
                    .iter()
                    .enumerate()
                    .rev()
                    .filter_map(move |(i, e)| e.contains(p, radius).then_some(Hit::Edge(i))),
            )
            .chain(nodes(true))
    }
}

fn ink(rgb: u32, alpha: u8) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, alpha);
    paint
}

fn short_caption(label: &str) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let mut chars = label.trim_start().chars().take_while(|c| !c.is_control());
    let mut text: String = chars.by_ref().take(81).collect();
    if text.chars().count() > 80 {
        if let Some((end, _)) = text.grapheme_indices(true).next_back() {
            text.truncate(end);
        }
        text.push('…');
    }
    text
}

fn paint_label(
    image: &mut Pixmap,
    rect: Rect,
    caption: &str,
    light: bool,
    group: bool,
    backdrop: Option<u32>,
) -> Option<(String, Rect)> {
    use resvg::usvg;
    use unicode_segmentation::UnicodeSegmentation;
    let options = usvg::Options {
        fontdb: crate::fonts::svg_fonts().clone(),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let width = rect.width() - 12.;
    let height = rect.height() - 6.;
    let size = (rect.height() * 0.32)
        .clamp(11., 18.)
        .min((width / 6.).max(11.));
    let color = if light { "#16161a" } else { "#fafafd" };
    let weight = if group { 700 } else { 400 };
    let fit = |text: &str| {
        let safe = text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="840" height="480"><text x="0" y="24" font-family="sans-serif" font-size="{size}" font-weight="{weight}" fill="{color}">{safe}</text></svg>"#
        );
        let tree = usvg::Tree::from_str(&svg, &options).ok()?;
        let bounds = tree.root().bounding_box();
        (bounds.width() > 0. && bounds.width() <= width && bounds.height() <= height)
            .then_some((tree, bounds))
    };
    let (label, (tree, bounds)) = if let Some(full) = fit(caption) {
        (caption.to_owned(), full)
    } else {
        let cuts = caption
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        let (mut low, mut high) = (1, cuts.len());
        let mut best = None;
        while low < high {
            let mid = (low + high) / 2;
            let part = format!("{}…", caption[..cuts[mid]].trim_end());
            if let Some(result) = fit(&part) {
                best = Some((part, result));
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        best?
    };
    let x = if group {
        6.
    } else {
        (rect.width() - bounds.width()) / 2.
    };
    let y = if group {
        3.
    } else {
        (rect.height() - bounds.height()) / 2.
    };
    let transform = Transform::from_translate(
        rect.left() + x - bounds.left(),
        rect.top() + y - bounds.top(),
    );
    let area = Rect::from_xywh(
        rect.left() + x - 4.,
        rect.top() + y - 2.,
        bounds.width() + 8.,
        bounds.height() + 4.,
    )?;
    if let Some(rgb) = backdrop {
        image.fill_rect(area, &ink(rgb, 255), Transform::identity(), None);
    }
    resvg::render(&tree, transform, &mut image.as_mut());
    Some((label, area))
}

pub(crate) fn load(
    vault: &Vault,
    path: String,
    light: bool,
    lang: vault::UiLanguage,
    cancelled: impl Fn() -> bool,
) -> vault::Result<preview::Content> {
    render(vault.board(&path)?, path, light, lang, cancelled)
}

pub(crate) fn render(
    board: Board,
    path: String,
    light: bool,
    lang: vault::UiLanguage,
    cancelled: impl Fn() -> bool,
) -> vault::Result<preview::Content> {
    if board.nodes.len() > 4096 || board.edges.len() > 8192 {
        return Err(lang
            .text(
                "Для просмотра большого холста откройте его во вкладке",
                "Open this large canvas in a tab",
            )
            .into());
    }
    let mut image = Pixmap::new(WIDTH, HEIGHT).ok_or("Canvas thumbnail allocation failed")?;
    let (paper, outline, wire) = if light {
        (0xf6f6f6, 0x757580, 0x97979f)
    } else {
        (0x222226, 0xaaaab4, 0x777780)
    };
    let identity = Transform::identity();
    image.fill_rect(
        Rect::from_xywh(0., 0., WIDTH as f32, HEIGHT as f32).unwrap(),
        &ink(paper, 255),
        identity,
        None,
    );
    let mut nodes = Vec::with_capacity(board.nodes.len());
    let mut edges = Vec::with_capacity(board.edges.len());
    let mut labels_left = 96;
    let mut groups = 0;
    let mut bounds = None;
    if let Some(first) = board.nodes.first() {
        // Translate before converting to f32 to keep small cards at extreme coordinates.
        let left = board.nodes.iter().map(|n| n.x).min().unwrap_or(first.x) as f64;
        let top = board.nodes.iter().map(|n| n.y).min().unwrap_or(first.y) as f64;
        let right = board
            .nodes
            .iter()
            .map(|n| n.x as f64 + n.width as f64)
            .fold(left, f64::max);
        let bottom = board
            .nodes
            .iter()
            .map(|n| n.y as f64 + n.height as f64)
            .fold(top, f64::max);
        bounds = Some([left, top, right, bottom]);
        let scale =
            ((WIDTH as f64 - 56.) / (right - left)).min((HEIGHT as f64 - 56.) / (bottom - top));
        let x = (WIDTH as f64 - (right - left) * scale) / 2.;
        let y = (HEIGHT as f64 - (bottom - top) * scale) / 2.;
        let boxes = board
            .nodes
            .iter()
            .map(|n| {
                Bounds::new(
                    point(
                        px((x + (n.x as f64 - left) * scale) as f32),
                        px((y + (n.y as f64 - top) * scale) as f32),
                    ),
                    size(
                        px((n.width as f64 * scale).max(2.) as f32),
                        px((n.height as f64 * scale).max(2.) as f32),
                    ),
                )
            })
            .collect::<Vec<_>>();
        for (n, &area) in board.nodes.iter().zip(&boxes) {
            let (kind, label) = match &n.kind {
                Kind::Group { label, .. } => ("group", label.as_deref().unwrap_or_default()),
                Kind::Text { text } => ("text", text.as_str()),
                Kind::File { file, .. } => ("file", file.as_str()),
                Kind::Link { url } => ("link", url.as_str()),
            };
            let caption = short_caption(label);
            nodes.push(Region {
                id: n.id.clone(),
                kind,
                caption,
                label: None,
                area,
                original: [n.x as i64, n.y as i64, n.width as i64, n.height as i64],
            });
        }
        let stroke = Stroke {
            width: 2.,
            ..Default::default()
        };
        // Avoid shaping thousands of labels on pathological overlapping boards.
        // Prefer the foreground cards in reverse document order.
        let mut eligible = vec![false; nodes.len()];
        for i in [false, true]
            .into_iter()
            .flat_map(|group| {
                nodes.iter().enumerate().rev().filter_map(move |(i, node)| {
                    ((node.kind == "group") == group
                        && !node.caption.is_empty()
                        && node.area.size.width >= px(42.)
                        && node.area.size.height >= px(20.))
                    .then_some(i)
                })
            })
            .take(192)
        {
            eligible[i] = true;
        }
        // Groups sit behind wires and cards. Preserve document order within each layer.
        for group in [true, false] {
            if !group {
                for edge in &board.edges {
                    if cancelled() {
                        return Err("Preview closed".into());
                    }
                    let [a, b, c, d] = edge_curve(
                        boxes[board.index[&edge.from_node]],
                        boxes[board.index[&edge.to_node]],
                        edge,
                    );
                    // Preserve port direction while keeping outward bends inside the thumbnail.
                    let inset = |p: Point<Pixels>| {
                        point(
                            p.x.clamp(px(4.), px(WIDTH as f32 - 4.)),
                            p.y.clamp(px(4.), px(HEIGHT as f32 - 4.)),
                        )
                    };
                    let (b, c) = (inset(b), inset(c));
                    let curve = [a, b, c, d];
                    let end_name = |end| if end == End::Arrow { "arrow" } else { "none" };
                    edges.push(Connection {
                        id: edge.id.clone(),
                        caption: short_caption(edge.label.as_deref().unwrap_or_default()),
                        from: board.index[&edge.from_node],
                        to: board.index[&edge.to_node],
                        ends: [end_name(edge.from_end), end_name(edge.to_end)],
                        curve,
                        label: None,
                    });
                    let mut line = PathBuilder::new();
                    line.move_to(a.x.into(), a.y.into());
                    line.cubic_to(
                        b.x.into(),
                        b.y.into(),
                        c.x.into(),
                        c.y.into(),
                        d.x.into(),
                        d.y.into(),
                    );
                    for (tail, head, end) in [(b, a, edge.from_end), (c, d, edge.to_end)] {
                        if end == End::Arrow {
                            let delta = head - tail;
                            let unit =
                                delta * (1. / f32::from(delta.x).hypot(f32::from(delta.y)).max(1.));
                            let side = point(-unit.y, unit.x) * 4.;
                            let left = head - unit * 9. + side;
                            let right = head - unit * 9. - side;
                            line.move_to(left.x.into(), left.y.into());
                            line.line_to(head.x.into(), head.y.into());
                            line.line_to(right.x.into(), right.y.into());
                        }
                    }
                    if let Some(curve) = line.finish() {
                        image.stroke_path(
                            &curve,
                            &ink(color(edge.color.as_deref(), wire), 220),
                            &stroke,
                            identity,
                            None,
                        );
                    }
                    let connection = edges.last_mut().unwrap();
                    if !connection.caption.is_empty() && labels_left > 0 {
                        let mid = cubic(curve, 0.5);
                        let x = f32::from(mid.x);
                        let y = f32::from(mid.y);
                        let half = 84_f32.min(x).min(WIDTH as f32 - x);
                        if half >= 22.
                            && (12. ..=HEIGHT as f32 - 12.).contains(&y)
                            && let Some(area) = Rect::from_xywh(x - half, y - 12., half * 2., 24.)
                        {
                            labels_left -= 1;
                            connection.label = paint_label(
                                &mut image,
                                area,
                                &connection.caption,
                                light,
                                false,
                                Some(paper),
                            );
                        }
                    }
                }
            }
            for (i, (n, b)) in board.nodes.iter().zip(&boxes).enumerate() {
                if cancelled() {
                    return Err("Preview closed".into());
                }
                if matches!(n.kind, Kind::Group { .. }) != group {
                    continue;
                }
                groups += usize::from(group);
                let Some(rect) = Rect::from_xywh(
                    b.origin.x.into(),
                    b.origin.y.into(),
                    b.size.width.into(),
                    b.size.height.into(),
                ) else {
                    continue;
                };
                let tint = color(n.color.as_deref(), outline);
                if !group {
                    image.fill_rect(rect, &ink(paper, 255), identity, None);
                }
                image.fill_rect(
                    rect,
                    &ink(tint, if group { 24 } else { 75 }),
                    identity,
                    None,
                );
                image.stroke_path(
                    &PathBuilder::from_rect(rect),
                    &ink(tint, 240),
                    &stroke,
                    identity,
                    None,
                );
                if eligible[i] {
                    let caption = match &n.kind {
                        Kind::File { file, .. } => {
                            short_caption(file.rsplit('/').next().unwrap_or(file))
                        }
                        _ => nodes[i].caption.clone(),
                    };
                    nodes[i].label =
                        paint_label(&mut image, rect, &caption, light, group, None).map(|(s, _)| s);
                }
            }
        }
    }
    let mut pixels = image.take();
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let rgba = RgbaImage::from_raw(WIDTH, HEIGHT, pixels).ok_or("Invalid Canvas thumbnail")?;
    let picture = Arc::new(RenderImage::new([Frame::new(rgba)]));
    Ok(preview::Content {
        media: None,
        path,
        canvas: Some(Arc::new(Overview {
            nodes,
            edges,
            revision: board.file_revision().to_owned(),
            summary: json!({"revision":board.file_revision(),"nodes":board.nodes.len(),"groups":groups,"cards":board.nodes.len()-groups,
            "edges":board.edges.len(),"bounds":bounds,"savedData":true}),
        })),
        base: None,
        text: format!(
            "{} · {}   {} · {}",
            lang.text("Карточки", "Cards"),
            board.nodes.len() - groups,
            lang.text("Связи", "Edges"),
            board.edges.len()
        ),
        lines: vec![],
        pages: Default::default(),
        picture: Some((picture, [WIDTH, HEIGHT])),
    })
}
