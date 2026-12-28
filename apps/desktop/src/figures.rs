use super::*;
use std::collections::{HashMap, HashSet};
use vault::{Figure, FigureKind};
mod worker;
pub(super) use worker::worker;

struct Raster {
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
}

#[derive(Default)]
pub(super) struct Cache {
    pub(super) windows: HashMap<WindowId, Vec<Figure>>,
    light: bool,
    entries: HashMap<Figure, Option<Raster>>,
    pending: Option<Figure>,
}
impl Cache {
    pub(super) fn ready(&self, key: &Figure) -> bool {
        matches!(self.entries.get(key), Some(Some(_)))
    }
    pub(super) fn view(&self, key: &Figure) -> Option<AnyElement> {
        self.scaled_view(key, 1.)
    }
    pub(super) fn status(&self, key: &Figure) -> &'static str {
        match self.entries.get(key) {
            Some(Some(_)) => "rendered",
            Some(None) => "fallback",
            None if self.pending.as_ref() == Some(key) => "rendering",
            None => "source",
        }
    }
    pub(super) fn scaled_view(&self, key: &Figure, scale: f32) -> Option<AnyElement> {
        let r = self.entries.get(key)?.as_ref()?;
        let image = div()
            .w(px(r.width * scale))
            .max_w_full()
            .aspect_ratio(r.width / r.height)
            .child(
                img(r.image.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            );
        let root = div()
            .min_w_0()
            .max_w_full()
            .flex()
            .justify_center()
            .items_center()
            .when(key.kind != FigureKind::Inline, |s| s.w_full().py_2())
            .when(key.kind == FigureKind::Mermaid, |s| s.rounded_md().px_2());
        Some(root.child(image).into_any_element())
    }
    pub(super) fn tile(&self, key: &Figure, line: usize) -> Option<live_media::Tile> {
        let r = self.entries.get(key)?.as_ref()?;
        Some(live_media::Tile {
            line,
            image: Arc::downgrade(&r.image),
            path: None,
            link: None,
            width: r.width,
            height: r.height,
        })
    }
}
pub(super) fn line_figures(line: &vault::ReadingLine) -> impl Iterator<Item = &Figure> {
    line.code
        .as_ref()
        .and_then(|c| c.header.as_ref())
        .and_then(|h| h.diagram.as_ref())
        .into_iter()
        .chain(line.spans.iter().filter_map(|(_, span)| match span {
            vault::Inline::Formula(f) => Some(f),
            _ => None,
        }))
}
impl Desk {
    pub(super) fn sync_figures(&mut self, cx: &mut Context<Self>) {
        let mut wanted = HashSet::new();
        let mut order = Vec::new();
        let mut add = |f: &Figure| {
            if wanted.len() < 128 && wanted.insert(f.clone()) {
                order.push(f.clone())
            }
        };
        let main = if self.preview() && !self.special_view() {
            self.page.as_slice()
        } else {
            &[]
        };
        let slides = self
            .slides
            .iter()
            .chain(self.window_slides.values())
            .flat_map(|show| show.rows.iter());
        for line in slides.chain(main.iter()).chain(
            self.split
                .iter()
                .chain(self.grid.branches.iter().map(|(_, p)| p))
                .filter(|p| {
                    p.state.reading && p.file.is_none() && !p.state.empty_tabs.contains(&true)
                })
                .flat_map(|p| p.page.iter()),
        ) {
            for f in line_figures(line) {
                add(f);
            }
        }
        for f in self.figures.windows.values().flatten() {
            add(f);
        }
        // Keep already-rendered figures while their source is revealed.
        // Never start a worker for hidden input or displace a visible figure.
        let mut hidden = HashSet::new();
        if self.workspace.live {
            for (_, view) in self.media_views().filter(|(_, v)| !v.reading) {
                view.visit_figures(true, &mut |f, editing| {
                    if !editing {
                        add(f)
                    } else if self.figures.ready(f) {
                        hidden.insert(f.clone());
                    }
                });
            }
        }
        if self.workspace.live {
            for link in self.visible_mirrors() {
                if let Some(cards) = link.cards() {
                    if let Some(tab) = self.link_source(link.source) {
                        tab.surface().visit_figures(false, &mut |f, _| add(f));
                    }
                    cards.assets(|asset| {
                        if let vault::LiveAsset::Formula(f) = asset {
                            add(f);
                        }
                    });
                }
            }
        }
        for v in self.board.iter().chain(
            self.split
                .iter()
                .chain(self.grid.branches.iter().map(|(_, pane)| pane))
                .filter_map(|p| match p.file.as_ref()? {
                    pane_file::Preview::Board(v) => Some(v.as_ref()),
                    _ => None,
                }),
        ) {
            v.request_card_syntax(cx);
            v.visit_card_figures(&mut add);
        }
        // Preview math shares the raster budget, behind the workspace and visible cards.
        if let Some(Ok(content)) = self.hover.as_ref().and_then(|h| h.result.as_ref()) {
            for (_, line) in content.page_lines() {
                for f in reading::source::formulas(line) {
                    add(f);
                }
            }
        }
        if order.iter().all(|f| self.figures.entries.contains_key(f)) {
            wanted.extend(hidden);
        }
        let light = self.appearance.light;
        let cache = &mut self.figures;
        cache.entries.retain(|f, r| {
            if !wanted.contains(f) || light != cache.light {
                if let Some(r) = r.take() {
                    cx.drop_image(r.image, None)
                }
                return false;
            }
            true
        });
        cache.light = light;
        if cache.pending.is_some() {
            return;
        }
        let Some(key) = order.into_iter().find(|f| !cache.entries.contains_key(f)) else {
            return;
        };
        let pixels = cache
            .entries
            .values()
            .flatten()
            .map(|r| r.width * r.height * 4.)
            .sum::<f32>();
        if pixels >= 12_000_000. {
            return;
        }
        cache.pending = Some(key.clone());
        cx.spawn(async move |this, cx| {
            let task = key.clone();
            let result = cx
                .background_executor()
                .spawn(async move { worker::raster(&task, light) })
                .await;
            let _ = this.update(cx, |s, cx| {
                let cache = &mut s.figures;
                if cache.pending.as_ref() != Some(&key) {
                    return;
                }
                cache.pending = None;
                if cache.light == light {
                    cache.entries.insert(
                        key,
                        result.map(|buf| Raster {
                            width: buf.width() as f32 / 2.,
                            height: buf.height() as f32 / 2.,
                            image: Arc::new(RenderImage::new([image::Frame::new(buf)])),
                        }),
                    );
                }
                cx.notify()
            });
        })
        .detach();
    }
}
