use super::*;
mod arrange;
mod diagram;
mod edit;
pub(super) mod thumbnail;
pub(crate) use edit::LiveReview;
mod find;
mod geometry;
mod group_jump;
mod help;
mod history;
mod markdown;
mod mcp;
mod note_tasks;
pub(crate) use mcp::target_detail;
mod card_code;
mod card_scroll;
mod connections;
mod documents;
mod nudge;
mod open;
mod options;
mod search;
mod selection;
mod traversal;
pub(super) use history::{Cache, CanvasHistoryScope};
use vault::CanvasOptions as Options;
#[cfg(test)]
pub(crate) mod limits;
mod refresh;
mod wire;
use vault::board::{Board, End, Kind, Node, Side};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum SourceCheck {
    #[default]
    Idle,
    Poll,
    Forced,
}

#[derive(Default)]
pub(super) struct View {
    generation: Arc<()>,
    source_check: SourceCheck,
    refresh_cards: bool,
    base_tiles: documents::Tiles,
    document_nodes: Vec<usize>,
    cards: Arc<vault::board::CardWatch>,
    external: Option<String>,
    history: Option<history::History>,
    steps: history::Steps,
    arrange: Option<arrange::Menu>,
    group_jump: Option<group_jump::Picker>,
    diagram: Option<std::rc::Rc<diagram::Job>>,
    read_only: bool,
    write_scope: Arc<()>,
    options_open: bool,
    png_export: Option<diagram::Export>,
    edit: Option<edit::Edit>,
    pub(super) pending: Option<Task<()>>,
    pub(super) error: Option<String>,
    pub path: String,
    pub images: Arc<Vec<String>>,
    primary_images: usize,
    pub data: Board,
    pub previews: std::collections::HashMap<String, vault::board::CardPreview>,
    view_group: std::sync::Weak<()>,
    parked_cards: Option<Box<history::CardState>>,
    card_folds: markdown::CardFolds,
    unwrapped: card_code::Unwrapped,
    base_sources: card_code::BaseSources,
    code_queue: std::cell::RefCell<Vec<vault::LiveCode>>,
    figure_sources:
        std::collections::HashMap<String, std::collections::BTreeMap<usize, vault::Figure>>,
    pub bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    pub(super) marked: Option<vault::CanvasMatch>,
    excerpt: Option<search::Excerpt>,
    mention_input: Option<(Box<vault::board::CardDraft>, String, std::ops::Range<usize>)>,
    find: Option<find::Find>,
    deferred_find: Option<Box<find::SavedFind>>,
    center: Point<Pixels>,
    extent: Size<Pixels>,
    pan: Point<Pixels>,
    pub(super) zoom: f32,
    wire: Option<wire::Wire>,
    hot_node: Option<usize>,
    selected_edge: Option<usize>,
    selected_node: Option<usize>,
    explicit_layer: Option<usize>,
    multi: std::collections::BTreeSet<usize>,
    toolbar_scroll: ScrollHandle,
    card_scroll: card_scroll::Positions,
    pending_scroll_sources: std::collections::HashMap<String, [u8; 32]>,
    scroll_drag: Option<card_scroll::Drag>,
    resume: Option<Box<selection::Resume>>,
    saved_selection: Option<vault::BoardSelection>,
    pending_selection: Vec<String>,
    pending_edge: Option<String>,
    marquee: Option<Bounds<Pixels>>,
    gesture: Option<geometry::Gesture>,
    camera: Option<(Point<Pixels>, f32)>,
    drag: Option<(Point<Pixels>, Point<Pixels>)>,
    pan_drag: Option<(MouseButton, Point<Pixels>, Point<Pixels>)>,
    space_key: Option<(gpui::Subscription, gpui::Subscription)>,
    help_open: bool,
}
impl View {
    fn move_pending(&self) -> bool {
        self.pending.is_some()
            || self.history.is_some()
            || self.arrange.is_some()
            || self.mention_input.is_some()
            || self.drag.is_some()
            || self.marquee.is_some()
    }
}
impl Desk {
    pub(super) fn board_move_pending(&self) -> bool {
        self.board.as_ref().is_some_and(View::move_pending)
    }

    pub(super) fn canvas_changes_pending(&self, affected: impl Fn(&str) -> bool, cx: &App) -> bool {
        let panes = self
            .split
            .iter()
            .chain(self.grid.branches.iter().map(|(_, pane)| pane))
            .filter_map(|pane| match pane.file.as_ref()? {
                pane_file::Preview::Board(view) => Some(view.as_ref()),
                _ => None,
            });
        self.board.iter().chain(panes).any(|view| {
            affected(&view.path)
                && (view.move_pending()
                    || view.gesture.is_some()
                    || view.wire.is_some()
                    || view.edit.is_some()
                    || view.scroll_drag.is_some()
                    || view.find_composing(cx))
        })
    }

    pub(crate) fn preview_explorer_cards(
        &mut self,
        files: Vec<String>,
        aim: tree_selection::TreeAim,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use gpui_component::WindowExt as _;
        if w.has_active_dialog(cx) || self.mcp_dialog_open() || self.jump_busy(cx) {
            return false;
        }
        let Some(view) = self.board.as_ref() else {
            return false;
        };
        let bounds = view.bounds.get();
        let local = match aim {
            tree_selection::TreeAim::Pointer(screen) => screen - w.bounds().origin,
            tree_selection::TreeAim::Canvas { path, revision }
                if path == view.path && revision == view.data.file_revision() =>
            {
                bounds.origin + middle(view)
            }
            _ => return false,
        };
        let pos = local - bounds.origin;
        if !bounds.contains(&local) || pos.y < px(48.) || !view.accepts_file_cards() {
            return false;
        }
        self.drop_canvas_files(files, pos, w, cx);
        if self.board.as_ref().is_some_and(|v| v.edit.is_some()) {
            w.activate_window();
            cx.notify();
            return true;
        }
        false
    }
}

impl View {
    pub(crate) fn accepts_file_cards(&self) -> bool {
        !self.read_only
            && self.viewport_ready()
            && self.external.is_none()
            && !self.options_open
            && self.find.is_none()
            && self.camera.is_none()
            && self.nudge_preview().is_none()
            && !self.data.file_revision().is_empty()
    }

    pub(crate) fn graph_source_current(&self, revision: &str) -> bool {
        self.data.file_revision() == revision
            && self.pending.is_none()
            && self.edit.is_none()
            && self.external.is_none()
            && self.nudge_preview().is_none()
            && self.gesture.is_none()
            && self.wire.is_none()
    }
}

fn color(value: Option<&str>, fallback: u32) -> u32 {
    match value.unwrap_or_default() {
        "1" => 0xe75d63,
        "2" => 0xe79544,
        "3" => 0xd8b441,
        "4" => 0x53b779,
        "5" => 0x44aec6,
        "6" => 0xa879eb,
        v if v.starts_with('#') && v.len() == 7 => {
            u32::from_str_radix(&v[1..], 16).unwrap_or(fallback)
        }
        _ => fallback,
    }
}
fn rect(n: &Node) -> Bounds<Pixels> {
    Bounds::new(
        point(px(n.x as f32), px(n.y as f32)),
        size(px(n.width as f32), px(n.height as f32)),
    )
}
fn automatic_side(r: Bounds<Pixels>, other: Point<Pixels>) -> Side {
    let d = other - r.center();
    if f32::from(d.x.abs()) * f32::from(r.size.height)
        >= f32::from(d.y.abs()) * f32::from(r.size.width)
    {
        if d.x >= px(0.) {
            Side::Right
        } else {
            Side::Left
        }
    } else if d.y >= px(0.) {
        Side::Bottom
    } else {
        Side::Top
    }
}

fn resolved_sides(
    a: Bounds<Pixels>,
    b: Bounds<Pixels>,
    from: Option<Side>,
    to: Option<Side>,
    same: bool,
) -> (Side, Side) {
    if same {
        Side::loop_sides(from, to)
    } else {
        (
            from.unwrap_or_else(|| automatic_side(a, b.center())),
            to.unwrap_or_else(|| automatic_side(b, a.center())),
        )
    }
}

fn anchor(r: Bounds<Pixels>, other: Point<Pixels>, side: Option<Side>) -> Point<Pixels> {
    let c = r.center();
    let side = side.unwrap_or_else(|| automatic_side(r, other));
    match side {
        Side::Left => point(r.left(), c.y),
        Side::Right => point(r.right(), c.y),
        Side::Top => point(c.x, r.top()),
        Side::Bottom => point(c.x, r.bottom()),
    }
}
fn control_point(p: Point<Pixels>, center: Point<Pixels>, length: f32) -> Point<Pixels> {
    let d = p - center;
    p + d * (length / f32::from(d.x.abs() + d.y.abs()).max(0.001))
}
fn cubic([a, b, c, d]: [Point<Pixels>; 4], t: f32) -> Point<Pixels> {
    let s = 1. - t;
    a * (s * s * s) + b * (3. * s * s * t) + c * (3. * s * t * t) + d * (t * t * t)
}
// The interpolation error of a segment of width h is bounded by
// max(|B''|) * h² / 8. Aim for half a pixel up to the existing 24-step cap.
fn curve_steps([a, b, c, d]: [Point<Pixels>; 4]) -> usize {
    let norm = |p: Point<Pixels>| f32::from(p.x).hypot(f32::from(p.y));
    let curvature = norm((a - b) + (c - b)).max(norm((b - c) + (d - c)));
    (1.5 * curvature).sqrt().ceil().clamp(1., 24.) as usize
}
fn edge_curve(
    a: Bounds<Pixels>,
    b: Bounds<Pixels>,
    edge: &vault::board::Edge,
) -> [Point<Pixels>; 4] {
    routed_curve(
        a,
        b,
        edge.from_side,
        edge.to_side,
        edge.from_node == edge.to_node,
    )
}
fn routed_curve(
    a: Bounds<Pixels>,
    b: Bounds<Pixels>,
    from: Option<Side>,
    to: Option<Side>,
    same: bool,
) -> [Point<Pixels>; 4] {
    let (from, to) = resolved_sides(a, b, from, to, same);
    let p = anchor(a, b.center(), Some(from));
    let q = anchor(b, a.center(), Some(to));
    let delta = q - p;
    let length = (f32::from(delta.x).hypot(f32::from(delta.y)) * 0.45).clamp(16., 240.);
    [
        p,
        control_point(p, a.center(), length),
        control_point(q, b.center(), length),
        q,
    ]
}
fn show_label(scale: f32, span: Point<Pixels>, marked: bool) -> bool {
    marked || scale > 0.22 || span.x.abs() >= px(96.) || span.y.abs() >= px(48.)
}
// Avoid allocating a separate UI element for every pixel of a tiny repeating background.
fn tile_grid(
    space: Size<Pixels>,
    natural: [u32; 2],
    scale: f32,
) -> Option<(usize, usize, Size<Pixels>)> {
    let [tw, th] = natural.map(|v| px(v as f32 * scale));
    if tw < px(1.) || th < px(1.) {
        return None;
    }
    let cols = (f32::from(space.width) / f32::from(tw)).ceil() as usize;
    let rows = (f32::from(space.height) / f32::from(th)).ceil() as usize;
    (cols.saturating_mul(rows) <= 256).then_some((cols, rows, size(tw, th)))
}
fn paint_background(
    mut node: Div,
    image: Arc<RenderImage>,
    style: &str,
    space: Size<Pixels>,
    natural: [u32; 2],
    k: f32,
    tile_budget: &mut usize,
) -> Div {
    if style == "repeat"
        && let Some((cols, rows, tile)) = tile_grid(space, natural, k)
        && cols * rows <= *tile_budget
    {
        *tile_budget -= cols * rows;
        for row in 0..rows {
            for col in 0..cols {
                node = node.child(
                    img(image.clone())
                        .absolute()
                        .top(tile.height * row as f32)
                        .left(tile.width * col as f32)
                        .w(tile.width)
                        .h(tile.height),
                );
            }
        }
    } else {
        let fit = if style == "ratio" {
            ObjectFit::Contain
        } else {
            ObjectFit::Cover
        };
        node = node.child(img(image).absolute().inset_0().size_full().object_fit(fit));
    }
    node
}
// A cubic is contained in the convex hull of its control points.
fn curve_visible(curve: &[Point<Pixels>; 4], viewport: Size<Pixels>) -> bool {
    let pad = px(52.); // 96px centered labels, arrowheads and stroke
    !(curve.iter().all(|p| p.x < -pad)
        || curve.iter().all(|p| p.x > viewport.width + pad)
        || curve.iter().all(|p| p.y < -pad)
        || curve.iter().all(|p| p.y > viewport.height + pad))
}
fn middle(view: &View) -> Point<Pixels> {
    point(
        view.bounds.get().size.width * 0.5,
        view.bounds.get().size.height * 0.5 + px(24.),
    )
}
impl View {
    pub(super) fn restore(
        state: &vault::BoardState,
        vault: &Arc<Vault>,
        cx: &mut Context<Desk>,
    ) -> Self {
        let mut view = Self::loading(state.path.clone(), vault, cx);
        view.zoom = state.zoom;
        view.pan = point(px(state.pan[0]), px(state.pan[1]));
        view.saved_selection.clone_from(&state.selection);
        view
    }

    fn loading(path: String, vault: &Arc<Vault>, cx: &mut Context<Desk>) -> Self {
        let mut view = Self {
            path: path.clone(),
            zoom: 1.,
            ..Default::default()
        };
        let viewport = view.bounds.clone();
        let vault = vault.clone();
        let work = cx.background_executor().spawn(async move {
            let board = vault.board(&path)?;
            Prepared::new(path, board, &vault)
        });
        // The task belongs to the viewport, not to the path. Two panes can
        // display the same file with independent pan, zoom and lifetimes.
        view.pending = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |desk, cx| {
                let active = desk
                    .board
                    .as_ref()
                    .is_some_and(|v| std::rc::Rc::ptr_eq(&v.bounds, &viewport));
                let panes = desk
                    .split
                    .iter_mut()
                    .chain(desk.grid.branches.iter_mut().map(|(_, p)| p))
                    .filter_map(|p| match p.file.as_mut()? {
                        pane_file::Preview::Board(v) => Some(v.as_mut()),
                        _ => None,
                    });
                let Some(target) = desk
                    .board
                    .iter_mut()
                    .chain(panes)
                    .find(|v| std::rc::Rc::ptr_eq(&v.bounds, &viewport))
                else {
                    return;
                };
                let update_status = active && desk.status == target.summary();
                if let Some(done) = target.pending.take() {
                    done.detach();
                }
                match result {
                    Ok(ready) => {
                        target.center = ready.bounds.center();
                        target.extent = ready.bounds.size;
                        target.restore_camera();
                        target.data = ready.data;
                        target.images = ready.images;
                        target.primary_images = ready.primary_images;
                        target.code_queue.replace(ready.code_queue);
                        target.previews = ready.previews;
                        target.document_nodes = ready.document_nodes;
                        target.restore_scroll_sources();
                        target.restore_parked_cards();
                        target.restore_card_folds();
                        target.cards = ready.cards;
                        target.steps.check(&target.path, &target.data);
                        target.restore_saved_selection();
                        target.resume_view(cx);
                        let ids = std::mem::take(&mut target.pending_selection);
                        if let Some(id) = target.pending_edge.take()
                            && target.steps.available(false)
                        {
                            target.selected_edge =
                                target.data.edges.iter().position(|edge| edge.id == id);
                        } else if !ids.is_empty() && target.steps.available(false) {
                            target.set_nodes(
                                ids.iter()
                                    .filter_map(|id| target.data.index.get(id).copied())
                                    .collect(),
                            );
                        }
                    }
                    Err(error) => target.error = Some(error),
                }
                if update_status {
                    desk.status = target.summary();
                }
                if target.refresh_cards {
                    let path = target.path.clone();
                    desk.probe_local_boards(Some(&path), cx);
                }
                cx.notify()
            });
        }));
        view
    }

    fn set_read_only(&mut self, value: bool) {
        if self.read_only != value {
            self.read_only = value;
            // Even after unlocking, plans prepared before the lock must stay invalid.
            self.write_scope = Arc::default();
        }
    }

    fn summary(&self) -> String {
        if let Some(error) = &self.error {
            return error.clone();
        }
        if self.pending.is_some() {
            return format!("{} · Загрузка холста…", self.path);
        }
        format!(
            "{} · {} карточек · {} связей",
            self.path,
            self.data.nodes.len(),
            self.data.edges.len()
        )
    }
    #[cfg(test)]
    fn new(path: String, data: Board, vault: &Vault) -> Result<Self, String> {
        Ok(Prepared::new(path, data, vault)?.into_view())
    }
}
struct Prepared {
    document_nodes: Vec<usize>,
    cards: Arc<vault::board::CardWatch>,
    path: String,
    data: Board,
    images: Arc<Vec<String>>,
    primary_images: usize,
    code_queue: Vec<vault::LiveCode>,
    previews: std::collections::HashMap<String, vault::board::CardPreview>,
    bounds: Bounds<Pixels>,
}
impl Prepared {
    fn new(path: String, data: Board, vault: &Vault) -> Result<Self, String> {
        if data.nodes.len() > 3000
            || data.edges.len() > 6000
            || data.nodes.iter().any(|n| {
                n.width > 1000000
                    || n.height > 1000000
                    || n.x.unsigned_abs() > 8000000
                    || n.y.unsigned_abs() > 8000000
            })
        {
            return Err("Размер холста превышает пределы просмотра".into());
        }
        let bounds = data
            .nodes
            .iter()
            .map(rect)
            .reduce(|a, b| a.union(&b))
            .unwrap_or_default();
        let (previews, watch) = vault.board_watched_layouts(&path, &data);
        let cards = Arc::new(watch);
        // Defer parsing until the view is displayed. The queue retains only
        // shared block references, not extra copies of the Markdown.
        let code_queue = data
            .nodes
            .iter()
            .filter_map(|n| previews.get(&n.id))
            .flat_map(|p| p.blocks.iter())
            .filter_map(|b| match &b.style {
                vault::board::CardStyle::Code(c) if syntax::grammar(&c.info).is_some() => {
                    Some(c.info.clone())
                }
                _ => None,
            })
            .take(512)
            .collect();
        let mut images = vault.board_images(&data);
        for n in &data.nodes {
            if images.len() >= 32 {
                break;
            }
            if let Some(pic) = previews.get(&n.id).and_then(|line| line.picture.as_ref())
                && !images.contains(&pic.path)
            {
                images.push(pic.path.clone());
            }
        }
        let primary_images = images.len();
        markdown::append_card_images(&data, &previews, &mut images);
        let document_nodes = data
            .nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| {
                let card = previews.get(&n.id)?;
                (card.pdf.is_some() || card.blocks.iter().any(|b| !b.objects.is_empty()))
                    .then_some(i)
            })
            .collect();
        Ok(Self {
            document_nodes,
            cards,
            previews,
            path,
            images: Arc::new(images),
            primary_images,
            code_queue,
            data,
            bounds,
        })
    }
    fn into_view(self) -> View {
        let Self {
            document_nodes,
            cards,
            path,
            data,
            images,
            primary_images,
            code_queue,
            previews,
            bounds,
        } = self;
        View {
            cards,
            pending: None,
            error: None,
            path,
            data,
            images,
            primary_images,
            previews,
            view_group: Default::default(),
            parked_cards: None,
            card_folds: Default::default(),
            unwrapped: Default::default(),
            base_sources: Default::default(),
            code_queue: std::cell::RefCell::new(code_queue),
            figure_sources: Default::default(),
            bounds: Default::default(),
            marked: None,
            excerpt: None,
            mention_input: None,
            find: None,
            deferred_find: None,
            generation: Arc::default(),
            source_check: SourceCheck::Idle,
            refresh_cards: false,
            base_tiles: Default::default(),
            document_nodes,
            external: None,
            history: None,
            steps: Default::default(),
            arrange: None,
            group_jump: None,
            diagram: None,
            read_only: false,
            write_scope: Arc::default(),
            options_open: false,
            png_export: None,
            edit: None,
            center: bounds.center(),
            extent: bounds.size,
            pan: Default::default(),
            zoom: 1.,
            drag: None,
            pan_drag: None,
            space_key: None,
            help_open: false,
            gesture: None,
            wire: None,
            hot_node: None,
            selected_edge: None,
            selected_node: None,
            explicit_layer: None,
            multi: Default::default(),
            toolbar_scroll: ScrollHandle::default(),
            card_scroll: Default::default(),
            pending_scroll_sources: Default::default(),
            scroll_drag: None,
            resume: None,
            saved_selection: None,
            pending_selection: Vec::new(),
            pending_edge: None,
            marquee: None,
            camera: None,
        }
    }
}
impl View {
    fn scale(&self) -> f32 {
        let fit = |available: Pixels, extent: Pixels| {
            f32::from(available).max(1.) / f32::from(extent).max(1.)
        };
        self.zoom
            * fit(self.bounds.get().size.width - px(96.), self.extent.width)
                .min(fit(
                    self.bounds.get().size.height - px(144.),
                    self.extent.height,
                ))
                .min(1.)
    }
    pub(super) fn screen(&self, n: &Node) -> Bounds<Pixels> {
        let r = self.live_rect(n);
        let k = self.scale();
        Bounds::new(
            middle(self) + self.pan + (r.origin - self.center) * k,
            size(r.size.width * k, r.size.height * k),
        )
    }
    fn visible_cards(&self) -> impl Iterator<Item = &vault::board::CardPreview> {
        let size = self.bounds.get().size;
        let selected = self
            .selected_node
            .filter(|i| self.document_nodes.binary_search(i).is_ok());
        selected
            .into_iter()
            .chain(
                self.document_nodes
                    .iter()
                    .rev()
                    .copied()
                    .filter(move |i| Some(*i) != selected),
            )
            .filter_map(move |i| {
                let n = self.data.nodes.get(i)?;
                let card = self.previews.get(&n.id)?;
                let r = self.screen(n);
                (self.scale() > 0.22
                    && r.size.width >= px(48.)
                    && r.size.height >= px(64.)
                    && r.right() >= px(0.)
                    && r.bottom() >= px(0.)
                    && r.left() <= size.width
                    && r.top() <= size.height)
                    .then_some(card)
            })
    }

    pub(super) fn pdf_queue(&self) -> pdf::PreviewQueue {
        let mut queue = pdf::PreviewQueue::default();
        for card in self.visible_cards() {
            if let Some(t) = &card.pdf
                && queue.add(t, true)
            {
                break;
            }
            for (_, block) in card.visible_blocks() {
                for object in block.visible_objects() {
                    if let vault::board::CardObject::Pdf(t) = object
                        && queue.add(t, true)
                    {
                        return queue;
                    }
                }
            }
        }
        queue
    }
    pub(super) fn fit(&mut self) {
        self.marked = None;
        self.zoom = 1.;
        self.pan = Default::default();
        self.drag = None;
        self.pan_drag = None;
        self.gesture = None;
        self.wire = None;
        self.hot_node = None;
        self.selected_edge = None;
        self.selected_node = None;
        self.explicit_layer = None;
        self.multi.clear();
        self.marquee = None;
    }
    pub(super) fn magnify(&mut self, ratio: f32, offset: Point<Pixels>) {
        self.marked = None;
        let next = (self.zoom * ratio).clamp(0.1, 128.);
        self.pan = offset - (offset - self.pan) * (next / self.zoom);
        self.zoom = next;
    }
}
impl Desk {
    pub(super) fn board_command(c: &Cmd) -> bool {
        matches!(
            c,
            Cmd::PauseRecording(_)
                | Cmd::StopRecording
                | Cmd::CancelRecording
                | Cmd::PausePlayback
                | Cmd::SeekPlayback(_)
                | Cmd::StopPlayback
                | Cmd::Web
                | Cmd::WebTab(_)
                | Cmd::WebOp(_)
                | Cmd::Cycle(_)
                | Cmd::TabNumber(_)
                | Cmd::NewTab
                | Cmd::SelectEmpty(_)
                | Cmd::Open(_)
                | Cmd::Link(..)
                | Cmd::Follow(..)
                | Cmd::OpenFragment(..)
                | Cmd::WindowLink(..)
                | Cmd::FollowWindow(..)
                | Cmd::SplitLink(..)
                | Cmd::LinkBeside(..)
                | Cmd::FollowBeside(..)
                | Cmd::FollowSplit(..)
                | Cmd::Close
                | Cmd::Reopen
                | Cmd::CloseWindow
                | Cmd::CloseWithoutLayout
                | Cmd::DismissLayoutError
                | Cmd::ToggleLeft
                | Cmd::CycleLeft(_)
                | Cmd::RevealTree
                | Cmd::Page(_)
                | Cmd::Collapse(_)
                | Cmd::Graph(false)
                | Cmd::ResumeGraph
                | Cmd::New
                | Cmd::NewFolder
                | Cmd::NewCanvas
                | Cmd::CanvasExport
                | Cmd::CanvasGroup
                | Cmd::NewBase
                | Cmd::Folder
                | Cmd::RecentVault(_)
                | Cmd::Save
                | Cmd::Quick
                | Cmd::FindTabs
                | Cmd::RecentTabs
                | Cmd::TabHit(_)
                | Cmd::ClearRecent
                | Cmd::Palette
                | Cmd::Search
                | Cmd::FilesPane
                | Cmd::SearchPane
                | Cmd::Case
                | Cmd::Clear
                | Cmd::Settings
                | Cmd::Layouts
                | Cmd::SaveLayout
                | Cmd::LoadLayout(_)
                | Cmd::RemoveLayout(_)
                | Cmd::DismissLayouts
                | Cmd::GoBack
                | Cmd::GoForward
                | Cmd::Bookmark
                | Cmd::MarkTabs
                | Cmd::MarkSelection
                | Cmd::SelectTreeFiles
                | Cmd::CopyTreePaths
                | Cmd::CopyTreeLinks
                | Cmd::ClearSelection
                | Cmd::NewMarkGroup
                | Cmd::ManageMark(_)
                | Cmd::Bookmarks
                | Cmd::ToggleMark(_)
                | Cmd::MarkFile(_)
                | Cmd::VisitMark(_)
                | Cmd::MarkSearch
                | Cmd::RandomNote
                | Cmd::UniqueNote
                | Cmd::Today
                | Cmd::DailyDate
                | Cmd::Nearby(_)
                | Cmd::Store
                | Cmd::Cancel
        )
    }
    pub(super) fn board_states(&self) -> Vec<vault::BoardState> {
        let mut states = self.boards.clone();
        if let Some(view) = &self.board
            && let Some(s) = states.iter_mut().find(|s| s.path == view.path)
        {
            s.zoom = view.zoom;
            s.pan = [view.pan.x.into(), view.pan.y.into()];
            s.selection = view.layout_selection();
        }
        states
    }
    pub(super) fn leave_board(&mut self) {
        self.empty_tabs.fill(false);
        self.web.leave();
        self.pdf.leave();
        if self.board.is_some() {
            self.boards = self.board_states();
            if let Some(view) = self.board.as_mut() {
                self.canvas_cache.stash(view);
            }
            for state in &mut self.boards {
                state.active = false;
            }
            self.board = None;
        }
    }
    fn center_canvas_match(
        &mut self,
        bounds: &std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
        cx: &mut Context<Self>,
    ) {
        let Some(v) = self
            .board
            .as_mut()
            .filter(|v| std::rc::Rc::ptr_eq(&v.bounds, bounds))
        else {
            return;
        };
        let Some(target) = v.marked.clone() else {
            return;
        };
        let node = |id: &str| v.data.index.get(id).map(|&i| rect(&v.data.nodes[i]));
        let area = match &target {
            vault::CanvasMatch::Node(id) => node(id),
            vault::CanvasMatch::Edge(id) => v
                .data
                .edges
                .iter()
                .find(|e| &e.id == id)
                .and_then(|e| Some(node(&e.from_node)?.union(&node(&e.to_node)?))),
        };
        if let Some(area) = area {
            v.frame_area(area);
            if let vault::CanvasMatch::Edge(id) = &target
                && let Some(index) = v.data.edges.iter().position(|e| &e.id == id)
            {
                v.reveal_edge_label(index);
            }
        } else {
            v.marked = None;
            self.status = "Объект холста изменился · обновите поиск".into()
        }
        cx.notify()
    }
    pub(super) fn open_canvas_match(
        &mut self,
        path: String,
        hit: &vault::SearchHit,
        source: Option<PaneTarget>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_hit = None;
        if !self.workspace.search_enabled {
            return;
        }
        self.open_card_match(path, hit, source, true, w, cx)
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn place_saved_object(
        &mut self,
        path: String,
        target: vault::CanvasMatch,
        revision: String,
        location: Option<(u32, u32, std::ops::Range<usize>)>,
        opening: crate::search_panel::SearchOpen,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let group = Arc::downgrade(&self.main_links[0].group);
        let vault = self.v.clone();
        let lang = self.appearance.language;
        let task = cx.background_executor().spawn(async move {
            let data = vault.board(&path)?;
            let exists = match &target {
                vault::CanvasMatch::Node(id) => data.index.contains_key(id),
                vault::CanvasMatch::Edge(id) => data.edges.iter().any(|e| &e.id == id),
            };
            if data.file_revision() != revision || !exists {
                return Err(lang
                    .text(
                        "Холст изменился. Обновите источник перехода",
                        "Canvas changed. Refresh the source view.",
                    )
                    .to_owned());
            }
            let excerpt = if let Some((row, column, span)) = location {
                let (_, text) = target.editable_field(&data).ok_or_else(|| {
                    lang.text(
                        "Поле холста изменилось. Обновите граф",
                        "Canvas field changed. Refresh the graph.",
                    )
                    .to_owned()
                })?;
                Some(
                    search::Excerpt::graph_link(text, row, column, span).ok_or_else(|| {
                        lang.text("Обновите граф", "Refresh the graph").to_owned()
                    })?,
                )
            } else {
                None
            };
            Prepared::new(path, data, &vault).map(|prepared| (prepared, target, excerpt))
        });
        self.defer_hit(task, w, cx, move |result, desk, w, cx| {
            if !desk.workspace.canvas
                || desk.mcp_dialog_open()
                || (opening != crate::search_panel::SearchOpen::Current
                    && !group.ptr_eq(&Arc::downgrade(&desk.main_links[0].group)))
            {
                return;
            }
            match result {
                Ok((prepared, target, excerpt)) => {
                    let mut view = prepared.into_view();
                    view.excerpt = excerpt;
                    view.marked = Some(target);
                    desk.place_canvas_match(view, opening, w, cx);
                }
                Err(message) => {
                    desk.status = message;
                    cx.notify();
                }
            }
        });
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn draft_canvas_mention(
        &mut self,
        owner: Option<EntityId>,
        stamp: Arc<()>,
        path: String,
        target: String,
        rev: String,
        hit: vault::mentions::Mention,
        expected: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vault = self.v.clone();
        let format = self.workspace.links;
        let task = cx.background_executor().spawn(async move {
            let replacement = vault.canvas_mention_markup(&path, &target, &hit, format)?;
            if expected.is_some_and(|e| e != replacement) {
                return Err("Обновите предложение ссылки".to_string());
            }
            let (board, card, draft, range) =
                vault.canvas_mention_draft(&path, &target, &rev, &hit, format, &replacement)?;
            Prepared::new(path, board, &vault).map(|p| (p, card, draft, range))
        });
        self.defer_hit(task, w, cx, move |result, desk, w, cx| {
            if !desk.workspace.canvas
                || desk.mcp_dialog_open()
                || desk.workspace.links != format
                || !desk.backlink_current(owner, &stamp, cx)
            {
                return;
            }
            match result {
                Ok((prepared, card, text, range)) => {
                    let mut view = prepared.into_view();
                    view.marked = Some(vault::CanvasMatch::Node(card.id().to_owned()));
                    view.mention_input = Some((Box::new(card), text, range));
                    desk.reveal_canvas_match(view, false, w, cx);
                }
                Err(message) => {
                    desk.status = message;
                    cx.notify();
                }
            }
        });
    }

    pub(super) fn open_card_match(
        &mut self,
        path: String,
        hit: &vault::SearchHit,
        source: Option<PaneTarget>,
        search: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.resolve_canvas_hit(
            path,
            hit,
            crate::search_navigation::ResultOrigin::Direct(source, search),
            crate::search_panel::SearchOpen::Current,
            w,
            cx,
        )
    }

    pub(crate) fn resolve_canvas_hit(
        &mut self,
        path: String,
        hit: &vault::SearchHit,
        origin: crate::search_navigation::ResultOrigin,
        opening: crate::search_panel::SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::search_panel::SearchOpen;
        let source = origin.pane();
        let target_group =
            (opening != SearchOpen::Current).then(|| Arc::downgrade(&self.main_links[0].group));
        self.pending_hit = None;
        if self.jump_busy(cx) || !origin.current(self, cx) {
            return;
        }
        if !self.workspace.canvas {
            self.status = "Включите «Холст» в настройках встроенных модулей".into();
            cx.notify();
            return;
        }
        let generation = if let Some(pane) = source {
            let Some(blocks) = self.blocks_mut(pane) else {
                return;
            };
            Some((pane, blocks.token()))
        } else {
            None
        };
        let vault = self.v.clone();
        let hit = hit.clone();
        let task = cx.background_executor().spawn(async move {
            let (data, range) = vault.board_for_hit_with_range(&path, &hit)?;
            let target = hit.canvas.clone();
            let mut excerpt = search::Excerpt::from(hit);
            if let (Some(mark), Some(span)) = (&target, range)
                && let Some((_, text)) = mark.editable_field(&data)
            {
                let (line, column) = search::CardCursor::default().advance(text, span.start);
                excerpt.location = Some((line, column, span));
            }
            Prepared::new(path, data, &vault).map(|p| (p, target, excerpt))
        });
        self.defer_hit(task, w, cx, move |result, s, w, cx| {
            if !origin.current(s, cx)
                || target_group.as_ref().is_some_and(|group| {
                    s.mcp_dialog_open() || !group.ptr_eq(&Arc::downgrade(&s.main_links[0].group))
                })
                || !s.workspace.canvas
                || generation.is_some_and(|(pane, token)| {
                    !s.blocks_mut(pane).is_some_and(|b| token.ptr_eq(&b.token()))
                })
            {
                return;
            }
            let (prepared, target, excerpt) = match result {
                Ok(pair) => pair,
                Err(error) => {
                    s.status = error;
                    cx.notify();
                    return;
                }
            };
            if let Some(pane) = source
                && !s.focus_base_host(pane, w, cx)
            {
                return;
            }
            let mut view = prepared.into_view();
            view.marked = target;
            view.excerpt = Some(excerpt);
            s.place_canvas_match(view, opening, w, cx);
        });
    }

    fn place_canvas_match(
        &mut self,
        view: View,
        opening: crate::search_panel::SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::search_panel::{SearchOpen, SearchPlace};
        match opening {
            SearchOpen::Duplicate => {
                if !self.can_open_document_tab(&view.path)
                    || (self.files_out.contains_key(&view.path)
                        && !self.focus_docked_document(&view.path, w, cx))
                {
                    return;
                }
                w.activate_window();
            }
            SearchOpen::Place(SearchPlace::Split { down }) => {
                if let Err(message) = self.quick_file_split(&view.path, down, w, cx) {
                    self.status = message;
                    cx.notify();
                    return;
                }
            }
            SearchOpen::WINDOW if !self.files_out.contains_key(&view.path) => {
                self.detach_canvas_match(view, w, cx);
                return;
            }
            _ => {}
        }
        self.reveal_canvas_match(view, opening == SearchOpen::WINDOW, w, cx);
    }

    pub(super) fn show_board(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        self.show_prepared_board(path, None, w, cx)
    }
    pub(super) fn show_prepared_board(
        &mut self,
        path: String,
        prepared: Option<View>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus_file_group(&path, w, cx) {
            return;
        }
        if !self.workspace.canvas {
            self.status = "Включите «Холст» в настройках встроенных модулей".into();
            cx.notify();
            return;
        }
        if !self.sync(w, cx) {
            return;
        }
        let mut view = prepared.unwrap_or_else(|| View::loading(path, &self.v, cx));
        self.leave_base();
        self.leave_graph();
        self.leave_board();
        if let Some(state) = self.boards.iter_mut().find(|s| s.path == view.path) {
            state.active = true;
            view.zoom = state.zoom;
            view.pan = point(px(state.pan[0]), px(state.pan[1]));
            // Explicit search/mention destinations already have a prepared view.
            if view.pending.is_some() {
                view.saved_selection.clone_from(&state.selection);
            }
        } else {
            self.boards.push(vault::BoardState {
                selection: None,
                path: view.path.clone(),
                active: true,
                pan: [0.; 2],
                zoom: 1.,
            });
        }
        view.view_group = Arc::downgrade(&self.main_links[0].group);
        self.canvas_cache.resume(&mut view);
        self.status = view.summary();
        self.visit_document(&view.path);
        let mention = view.mention_input.take();
        self.board = Some(view);
        self.view_focus.focus(w, cx);
        if let Some((card, text, range)) = mention {
            self.open_mention_input(*card, text, range, w, cx);
        }
        cx.notify()
    }
    pub(super) fn close_board(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.guard_active_file(cx) {
            return;
        }
        if self.file_host.is_some() {
            w.remove_window();
            return;
        }
        if self.return_parked_file(w, cx) {
            return;
        }
        let visual = self.remember_file();
        if self.close_shared(visual, w, cx) {
            return;
        }
        self.close_linked_file(cx);
        if let Some(view) = self.board.take() {
            self.boards.retain(|b| b.path != view.path);
            self.file_slots.retain(|(p, _)| p != &view.path);
            if self.after_file_close(visual, w, cx) {
                return;
            }
            if self.tabs.is_empty()
                && let Some(next) = self.boards.last()
            {
                self.show_board(next.path.clone(), w, cx);
                return;
            }
        }
        self.status = self
            .tabs
            .get(self.active)
            .map_or_else(|| "Нет открытых заметок".into(), |t| t.n.path.clone());
        self.focus_document(w, cx);
        cx.notify()
    }
    pub(super) fn board_hit(&mut self, p: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &self.board else { return };
        let p = p - view.bounds.get().origin;
        let Some(n) = view
            .data
            .nodes
            .iter()
            .rev()
            .find(|n| view.screen(n).contains(&p))
        else {
            return;
        };
        if let Some(target) = view.card_destination(n, &self.v) {
            target.activate(self, Default::default(), w, cx);
        }
    }
    fn card_text_run(
        &self,
        view: &View,
        node: &Node,
        line: &vault::ReadingLine,
        part: std::ops::Range<usize>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mark = view.preview_mark(&node.id, part.clone());
        let (text, overlay) =
            self.reader_range_selected(line, part.clone(), None, mark.clone(), None, true);
        view.track_preview(&text, mark);
        let visible = &line.spans[line.spans.partition_point(|(r, _)| r.end <= part.start)
            ..line.spans.partition_point(|(r, _)| r.start < part.end)];
        if visible.is_empty() {
            return text.into_any_element();
        }
        let layout = text.layout().clone();
        #[cfg(all(test, windows))]
        if node.id == "card-link" || node.id == "note-link" {
            smoke::canvas_hits::remember_link(
                &node.id,
                layout.clone(),
                visible[0].0.start.saturating_sub(part.start),
            );
        }
        let spans = visible.to_vec();
        let hit = move |p| {
            let index = layout.index_for_position(p).ok()? + part.start;
            if index >= part.end {
                return None;
            }
            spans.iter().find_map(|(range, action)| {
                if !range.contains(&index) {
                    return None;
                }
                match action {
                    vault::Inline::Link { .. } | vault::Inline::Tag(_) => {
                        Some((range.start, action.clone()))
                    }
                    _ => None,
                }
            })
        };
        let hover = hit.clone();
        let generation = view.generation.clone();
        let catalog = Arc::downgrade(&self.v);
        let bounds = view.bounds.clone();
        let id = node.id.clone();
        div()
            .relative()
            .child(text)
            .children(overlay)
            .child(
                canvas(
                    |b, w, _| w.insert_hitbox(b, HitboxBehavior::Normal),
                    move |_, box_id, w, _| {
                        if box_id.is_hovered(w) && hover(w.mouse_position()).is_some() {
                            w.set_cursor_style(CursorStyle::PointingHand, &box_id);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseUpEvent, w, cx| {
                    let Some(v) = s.board.as_mut().filter(|v| {
                        std::rc::Rc::ptr_eq(&v.bounds, &bounds)
                            && Arc::ptr_eq(&v.generation, &generation)
                    }) else {
                        return;
                    };
                    if e.modifiers.alt && !open::placement_chord(e.modifiers) {
                        return;
                    }
                    let Some((start, _)) = v.drag else { return };
                    let delta = e.position - start;
                    if delta.x.abs() + delta.y.abs() >= px(5.) {
                        return;
                    }
                    let local = e.position - bounds.get().origin;
                    if !v
                        .data
                        .nodes
                        .iter()
                        .rev()
                        .find(|n| v.screen(n).contains(&local))
                        .is_some_and(|n| n.id == id)
                    {
                        return;
                    }
                    let Some((index, action)) = hit(e.position) else {
                        return;
                    };
                    // A link in a file card takes precedence over opening the card itself.
                    v.drag = None;
                    v.gesture = None;
                    cx.stop_propagation();
                    if !hit(start).is_some_and(|(i, _)| i == index) {
                        return;
                    }
                    let Some(node) = v.data.index.get(&id).and_then(|i| v.data.nodes.get(*i))
                    else {
                        return;
                    };
                    let current = v.previews.get(&id).is_some_and(|card| {
                        card.visible_spans().any(|(span, now)| {
                            span.start == index
                                && match (now, &action) {
                                    (
                                        vault::Inline::Link { from, target },
                                        vault::Inline::Link {
                                            from: old,
                                            target: link,
                                        },
                                    ) => from == old && target == link,
                                    (vault::Inline::Tag(name), vault::Inline::Tag(old)) => {
                                        name == old
                                    }
                                    _ => false,
                                }
                        })
                    });
                    if !current
                        || !catalog.ptr_eq(&Arc::downgrade(&s.v))
                        || v.stale_card(node, &s.v)
                    {
                        s.status = s
                            .appearance
                            .language
                            .text("Обновите холст", "Refresh Canvas")
                            .into();
                        s.poll_boards(cx);
                        cx.notify();
                        return;
                    }
                    if let Some(target) = open::Destination::inline(v, node, &s.v, &action) {
                        target.click(s, e.modifiers, w, cx);
                    }
                }),
            )
            .into_any_element()
    }
    pub(super) fn board_view(&self, view: &View, cx: &Context<Self>) -> impl IntoElement {
        let lang = self.appearance.language;
        let light = self.appearance.light;
        let bg = if light { 0xf6f5f8 } else { 0x19181d };
        let card = if light { 0xffffff } else { 0x26252c };
        let ink = if light { 0x292733 } else { 0xe8e5ee };
        let stroke = if light { 0x898597 } else { 0x91899f };
        // Events can outlive a role swap, including between two views of one path.
        let generation = view.generation.clone();
        let current = move |desk: &Desk| {
            desk.board
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(&generation, &active.generation))
        };
        let pan = current.clone();
        let wheel = current.clone();
        let press = current.clone();
        let motion = current.clone();
        let release = current.clone();
        let outside = current.clone();
        let mut stage = div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .bg(rgb(bg))
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, _, cx| {
                if !wheel(s) {
                    return;
                }
                if let Some(v) = &mut s.board {
                    if v.pan_drag.is_some()
                        || v.drag.is_some()
                        || v.wire.is_some()
                        || v.scroll_drag.is_some()
                    {
                        return;
                    }
                    let delta = e.delta.pixel_delta(px(24.));
                    let modify = e.modifiers.control || e.modifiers.platform;
                    if v.space_key.is_none()
                        && !modify
                        && !e.modifiers.shift
                        && !e.modifiers.alt
                        && v.wheel_card(e.position, delta)
                    {
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if v.space_key.is_none() && s.workspace.canvas_options.vertical_wheel != modify
                    {
                        v.marked = None;
                        v.pan += if e.modifiers.shift && delta.x == px(0.) {
                            point(delta.y, px(0.))
                        } else {
                            delta
                        };
                    } else {
                        v.magnify(
                            (f32::from(delta.y) * 0.004).exp(),
                            e.position - v.bounds.get().origin - middle(v),
                        );
                    }
                    cx.notify()
                }
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    if pan(s)
                        && let Some(v) = s.board.as_mut().filter(|v| v.viewport_ready())
                    {
                        v.pan_drag = Some((MouseButton::Middle, e.position, v.pan));
                        s.view_focus.focus(w, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    if !press(s) || s.board.as_ref().is_some_and(|v| v.pan_drag.is_some()) {
                        return;
                    }
                    if let Some(v) = s
                        .board
                        .as_mut()
                        .filter(|v| v.space_key.is_some() && v.viewport_ready())
                    {
                        v.pan_drag = Some((MouseButton::Left, e.position, v.pan));
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if !e.modifiers.alt
                        && !e.modifiers.control
                        && !e.modifiers.platform
                        && !e.modifiers.shift
                        && s.board
                            .as_mut()
                            .is_some_and(|v| v.start_card_scroll(e.position))
                    {
                        s.view_focus.focus(w, cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if !e.modifiers.alt
                        && !e.modifiers.shift
                        && !e.modifiers.control
                        && e.click_count == 2
                        && let Some(v) = &s.board
                        && v.viewport_ready()
                        && v.markdown_at(e.position - v.bounds.get().origin)
                    {
                        s.board_hit(e.position, w, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if !e.modifiers.alt
                        && !e.modifiers.shift
                        && !e.modifiers.control
                        && e.click_count == 2
                        && s.edit_card_at(e.position, w, cx)
                    {
                        cx.stop_propagation();
                        return;
                    }
                    s.view_focus.focus(w, cx);
                    if let Some(v) = &mut s.board {
                        v.arrange = None;
                        if v.pick_marked_label(e.position - v.bounds.get().origin, e.modifiers.alt)
                        {
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        if !v.read_only
                            && !open::placement_chord(e.modifiers)
                            && v.start_wire(e, s.workspace.canvas_options.ctrl_drag)
                        {
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        v.options_open = false;
                        v.begin_drag(e, s.workspace.canvas_options)
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                if !motion(s) {
                    return;
                }
                if let Some(v) = &mut s.board {
                    if let Some((button, start, origin)) = v.pan_drag {
                        if e.pressed_button == Some(button) {
                            v.pan = origin + (e.position - start);
                            v.marked = None;
                        } else {
                            v.pan_drag = None;
                        }
                        cx.notify();
                        return;
                    }
                    if !e.dragging() {
                        v.scroll_drag = None;
                    } else if v.drag_card_scroll(e.position.y) {
                        cx.notify();
                        return;
                    }
                    if v.wire.is_some() {
                        v.follow_wire(e.position);
                        cx.notify();
                        return;
                    }
                    if !e.dragging() {
                        let hot = v.hover_node(e.position - v.bounds.get().origin);
                        if hot != v.hot_node {
                            v.hot_node = hot;
                            cx.notify()
                        }
                    }
                }
                if e.dragging()
                    && let Some(v) = &mut s.board
                    && let Some((start, pan)) = v.drag
                {
                    v.marked = None;
                    if v.marquee.is_some() {
                        v.draw_marquee(start, e.position);
                    } else if v.gesture.is_some() {
                        v.update_drag(
                            e.position - start,
                            geometry::Modifiers {
                                constrain: e.modifiers.shift,
                                free: v.space_key.is_some(),
                            },
                        )
                    } else {
                        v.pan = pan + (e.position - start);
                    }
                    cx.notify()
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseUpEvent, w, cx| {
                    if !release(s) {
                        return;
                    }
                    let Some(v) = s.board.as_mut() else { return };
                    if v.scroll_drag.take().is_some() {
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if v.wire.is_some() {
                        match v.end_wire(e.position, s.workspace.canvas_options) {
                            Some(Ok(wire::WireDrop::Connection(connection))) => {
                                s.review_connection(connection, w, cx)
                            }
                            Some(Ok(wire::WireDrop::Card(draft))) => {
                                s.choose_wire_card(draft, w, cx)
                            }
                            Some(Ok(wire::WireDrop::Remove(draft))) => {
                                s.review_wire_removal(draft, w, cx)
                            }
                            Some(Err(error)) => s.status = error,
                            None => {}
                        }
                        cx.notify();
                        return;
                    }
                    if let Some((start, _)) = v.drag.take() {
                        let d = e.position - start;
                        if v.marquee.is_some() {
                            v.draw_marquee(start, e.position);
                            v.finish_marquee(e.modifiers.shift);
                            cx.notify();
                            return;
                        }
                        v.update_drag(
                            d,
                            geometry::Modifiers {
                                constrain: e.modifiers.shift,
                                free: v.space_key.is_some(),
                            },
                        );
                        if let Some((draft, next, duplicate)) = v.finish_drag() {
                            s.review_geometry(draft, next, duplicate, w, cx);
                        } else if d.x.abs() + d.y.abs() < px(5.) {
                            let p = e.position - v.bounds.get().origin;
                            if open::placement_chord(e.modifiers)
                                && let Some(n) =
                                    v.data.nodes.iter().rev().find(|n| v.screen(n).contains(&p))
                                && let Some(target) = v.card_destination(n, &s.v)
                                && let Some(mode) = target.placement(e.modifiers)
                            {
                                target.activate(s, mode, w, cx);
                            } else if v.pick_at(p, e.modifiers.shift, e.modifiers.alt)
                                && (e.modifiers.control
                                    || e.modifiers.platform
                                    || !v.markdown_at(p))
                            {
                                s.board_hit(e.position, w, cx)
                            }
                        }
                        cx.notify()
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if outside(s)
                        && let Some(v) = &mut s.board
                        && (v.scroll_drag.take().is_some()
                            || v.drag.take().is_some()
                            || v.wire.is_some())
                    {
                        v.gesture = None;
                        v.marquee = None;
                        v.wire = None;
                        cx.notify()
                    }
                }),
            );
        for button in [MouseButton::Left, MouseButton::Middle] {
            let end = current.clone();
            let finish =
                move |s: &mut Desk, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Desk>| {
                    if end(s)
                        && let Some(v) = s.board.as_mut()
                        && let Some((active, start, origin)) = v.pan_drag
                        && active == button
                    {
                        v.pan = origin + (e.position - start);
                        v.marked = None;
                        v.pan_drag = None;
                        cx.notify();
                    }
                };
            stage = stage
                .on_mouse_up(button, cx.listener(finish.clone()))
                .on_mouse_up_out(button, cx.listener(finish));
        }
        let rects = view
            .data
            .nodes
            .iter()
            .map(|n| view.screen(n))
            .collect::<Vec<_>>();
        let k = view.scale();
        let mut marked_line = None;
        let mut marked_label = None;
        let mut lines = Vec::new();
        let mut labels = Vec::new();
        let viewport_size = view.bounds.get().size;
        for (edge_index, edge) in view.data.edges.iter().enumerate() {
            if viewport_size.width <= px(0.) || viewport_size.height <= px(0.) {
                break;
            }
            let a = rects[view.data.index[&edge.from_node]];
            let b = rects[view.data.index[&edge.to_node]];
            let curve = edge_curve(a, b, edge);
            if !curve_visible(&curve, viewport_size) {
                continue;
            }
            let search_target =
                matches!(&view.marked,Some(vault::CanvasMatch::Edge(id)) if id==&edge.id);
            let marked = view.selected_edge == Some(edge_index) || search_target;
            let on_top = search_target
                || (marked && !matches!(&view.marked, Some(vault::CanvasMatch::Edge(_))));
            let tint = if marked {
                0xa779ff
            } else if view.find_hit(true, edge_index) {
                if light { 0xba6a00 } else { 0xefba52 }
            } else {
                color(edge.color.as_deref(), stroke)
            };
            let line = (curve, edge.from_end, edge.to_end, tint);
            if on_top {
                marked_line = Some(line)
            } else {
                lines.push(line)
            }
            if let Some(bounds) = view.label_bounds(edge_index, curve) {
                let item = (bounds, edge_index, tint);
                if on_top {
                    marked_label = Some(item)
                } else {
                    labels.push(item)
                }
            }
        }
        lines.extend(marked_line);
        lines.extend(view.wire_preview());
        labels.extend(marked_label);
        let grid_origin = middle(view) + view.pan - view.center * view.scale();
        let step = self.workspace.canvas_options.pitch(k);
        let show_grid = self.workspace.canvas_options.dots;
        let viewport = view.bounds.clone();
        let desk = cx.weak_entity();
        let pending = view.marked.is_some();
        stage = stage.child(
            canvas(
                move |b, w, _| {
                    let prev = viewport.replace(b);
                    if prev != b {
                        if pending
                            && prev.size != b.size
                            && b.size.width > px(0.)
                            && b.size.height > px(0.)
                        {
                            let bounds = viewport.clone();
                            w.on_next_frame(move |_, cx| {
                                let _ = desk.update(cx, |s, cx| s.center_canvas_match(&bounds, cx));
                            });
                        }
                        w.request_animation_frame()
                    }
                },
                move |bounds, _, w, _| {
                    let mut dots = PathBuilder::stroke(px(1.5));
                    let mut x = f32::from(grid_origin.x).rem_euclid(step);
                    while show_grid && x < f32::from(bounds.size.width) {
                        let mut y = f32::from(grid_origin.y).rem_euclid(step);
                        while y < f32::from(bounds.size.height) {
                            let dot = bounds.origin + point(px(x), px(y));
                            dots.move_to(dot);
                            dots.line_to(dot + point(px(1.5), px(0.)));
                            y += step;
                        }
                        x += step;
                    }
                    if let Ok(path) = dots.build() {
                        w.paint_path(path, rgb(if light { 0xdad7df } else { 0x393740 }))
                    }
                    // Batch adjacent strokes without changing paint order. Keep
                    // each tessellation bounded even for a single-color board.
                    for run in lines.chunk_by(|a, b| a.3 == b.3) {
                        for batch in run.chunks(128) {
                            let mut line = PathBuilder::stroke(px(2.));
                            for &(curve, start, end, _) in batch {
                                let steps = curve_steps(curve);
                                let curve = curve.map(|p| p + bounds.origin);
                                let [p, b, c, q] = curve;
                                line.move_to(p);
                                for step in 1..=steps {
                                    line.line_to(cubic(curve, step as f32 / steps as f32))
                                }
                                for (tail, head, kind) in [(c, q, end), (b, p, start)] {
                                    if kind == End::Arrow {
                                        let d = head - tail;
                                        let u =
                                            d * (1. / f32::from(d.x).hypot(f32::from(d.y)).max(1.));
                                        let side = point(-u.y, u.x) * 4.;
                                        line.move_to(head - u * 9. + side);
                                        line.line_to(head);
                                        line.line_to(head - u * 9. - side);
                                    }
                                }
                            }
                            if let Ok(path) = line.build() {
                                w.paint_path(path, rgb(batch[0].3))
                            }
                        }
                    }
                },
            )
            .absolute()
            .inset_0(),
        );
        stage = view.paint_copy_sources(stage);
        let mut tile_budget = 1024;
        for (idx, (n, r)) in view.data.nodes.iter().zip(rects).enumerate() {
            if r.right() < px(0.)
                || r.bottom() < px(0.)
                || r.left() > view.bounds.get().size.width
                || r.top() > view.bounds.get().size.height
            {
                continue;
            }
            let tint = if view.selected_node == Some(idx)
                || view.multi.contains(&idx)
                || matches!(&view.marked,Some(vault::CanvasMatch::Node(id)) if id==&n.id)
            {
                0xa779ff
            } else if view.find_hit(false, idx) {
                if light { 0xba6a00 } else { 0xefba52 }
            } else {
                color(n.color.as_deref(), stroke)
            };
            let group = matches!(n.kind, Kind::Group { .. });
            let mut title = if k <= 0.22 {
                String::new()
            } else {
                match &n.kind {
                    Kind::Group { label, .. } => label.clone().unwrap_or_default(),
                    Kind::File { file, subpath } => {
                        format!("▤  {file}{}", subpath.as_deref().unwrap_or_default())
                    }
                    Kind::Link { url } => format!("↗  {url}"),
                    Kind::Text { .. } => String::new(),
                }
            };
            let mut node = div()
                .absolute()
                .left(r.left())
                .top(r.top())
                .w(r.size.width)
                .h(r.size.height)
                .overflow_hidden()
                .rounded_lg()
                .border_2()
                .border_color(rgb(tint))
                .bg(if group {
                    rgba((tint << 8) | 0x15)
                } else {
                    rgb(card)
                });
            let mut clickable = (self.workspace.web && matches!(n.kind, Kind::Link { .. }))
                || matches!(&n.kind,Kind::File{file,..} if self.v.is_base(file)||self.v.is_board(file)||file.to_ascii_lowercase().ends_with(".md"));
            if let Some(line) = view.previews.get(&n.id) {
                if let Some(t) = &line.pdf {
                    clickable = true;
                    if k > 0.22 {
                        let filename = t.path.rsplit('/').next().unwrap_or(&t.path);
                        title = format!("PDF  ·  {filename}  ·  с. {}", t.page);
                        if r.size.width >= px(48.) && r.size.height >= px(64.) {
                            let head = px((28. * k).clamp(18., 36.));
                            node = node.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex_none()
                                            .h(head)
                                            .px_2()
                                            .text_size(head * 0.49)
                                            .line_height(head)
                                            .truncate()
                                            .text_color(rgb(ink))
                                            .child(std::mem::take(&mut title)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_h_0()
                                            .w_full()
                                            .overflow_hidden()
                                            .child(self.pdf.page_content(t, false, true)),
                                    ),
                            );
                        }
                    }
                }
                if let Some(media) = &line.media {
                    clickable = true;
                    if k > 0.22 {
                        let name = media.caption.as_deref().unwrap_or_else(|| {
                            media.path.rsplit('/').next().unwrap_or(&media.path)
                        });
                        let kind =
                            if self.v.local_media(&media.path) == Some(vault::LocalMedia::Video) {
                                lang.text("Видео", "Video")
                            } else {
                                lang.text("Аудио", "Audio")
                            };
                        title = format!(
                            "▶  {kind}  {}\n{name}",
                            media.time.localized_range_label(lang)
                        );
                    }
                }
            }
            let mut background = false;
            let embedded = view
                .previews
                .get(&n.id)
                .and_then(|line| line.picture.as_ref());
            if let Some(path) = n
                .image_path()
                .or_else(|| embedded.map(|pic| pic.path.as_str()))
            {
                if let Some((image, natural)) = self.pictures.board_image(path) {
                    let style = match &n.kind {
                        Kind::Group {
                            background_style, ..
                        } => background_style.as_deref().unwrap_or("cover"),
                        _ => "ratio",
                    };
                    if let Some((width, height)) = embedded.and_then(|pic| pic.size) {
                        let w = width as f32;
                        let h = height.map_or_else(
                            || w * natural[1] as f32 / natural[0].max(1) as f32,
                            |h| h as f32,
                        );
                        let ratio = k
                            .min(f32::from(r.size.width) / w)
                            .min(f32::from(r.size.height) / h);
                        node = node.flex().items_center().justify_center().child(
                            img(image)
                                .w(px(w * ratio))
                                .h(px(h * ratio))
                                .object_fit(ObjectFit::Contain),
                        );
                    } else {
                        node = paint_background(
                            node,
                            image,
                            style,
                            r.size,
                            natural,
                            k,
                            &mut tile_budget,
                        );
                    }
                    if group {
                        background = true
                    } else {
                        title.clear();
                        clickable = true
                    }
                } else if let Some(error) = self.pictures.board_error(path) {
                    title = format!("{title} · {error} · {path}");
                }
            }
            if clickable && !view.markdown_node(n) {
                node = node
                    .cursor_pointer()
                    .hover(|d| d.border_color(rgb(0xaa86ef)))
            }
            let preview = view
                .previews
                .get(&n.id)
                .filter(|p| !p.text.is_empty() || !p.blocks.is_empty());
            if k > 0.22 && (!title.is_empty() || preview.is_some()) {
                let mut content = div()
                    .relative()
                    .p(px(14. * k.min(3.)))
                    .text_size(px(16. * k.min(4.)))
                    .line_height(px(23. * k.min(4.)))
                    .when(background, |d| d.bg(rgba((card << 8) | 0xd8)));
                if !title.is_empty() {
                    content = content.child(
                        div()
                            .when(preview.is_some(), |d| {
                                d.mb(px(12. * k.min(3.))).font_weight(FontWeight::SEMIBOLD)
                            })
                            .child(title),
                    )
                }
                if let Some(line) = preview {
                    content = content.child(self.card_markdown(view, n, line, cx));
                }
                if let Some(line) = preview
                    && ((view.selected_node == Some(idx) && view.multi.is_empty())
                        || view.preview_hit(&n.id).is_some())
                {
                    node = view.scrollable_card(node, content, n, line, cx);
                } else {
                    node = node.child(content);
                }
            }
            if !view.read_only && r.size.width >= px(32.) && r.size.height >= px(32.) {
                node = node.child(
                    div()
                        .absolute()
                        .bottom(px(3.))
                        .right(px(3.))
                        .size(px(10.))
                        .border_b_2()
                        .border_r_2()
                        .border_color(rgb(tint))
                        .cursor(gpui::CursorStyle::ResizeUpLeftDownRight),
                );
                if view.hot_node == Some(idx) || view.selected_node == Some(idx) {
                    for (grip, handle) in View::resize_handles(r) {
                        node = node.child(
                            div()
                                .absolute()
                                .left(handle.left() - r.left())
                                .top(handle.top() - r.top())
                                .w(handle.size.width)
                                .h(handle.size.height)
                                .cursor(grip.cursor()),
                        );
                    }
                }
            }
            stage = stage.child(node);
            if self.workspace.canvas_options.titles && r.size.width >= px(42.) && r.top() >= px(20.)
            {
                let caption = match &n.kind {
                    Kind::File { file, .. } => file.rsplit('/').next().unwrap_or(file),
                    Kind::Group { label, .. } => label.as_deref().unwrap_or_default(),
                    Kind::Link { url } => url.as_str(),
                    Kind::Text { .. } => "",
                };
                if !caption.is_empty() {
                    stage = stage.child(
                        div()
                            .absolute()
                            .left(r.left())
                            .top(r.top() - px(20.))
                            .max_w(r.size.width)
                            .truncate()
                            .text_xs()
                            .line_height(px(18.))
                            .px_1()
                            .rounded_sm()
                            .bg(rgb(bg))
                            .child(caption.to_owned()),
                    );
                }
            }
        }
        for (bounds, index, tint) in labels {
            let edge = &view.data.edges[index];
            let hit = view.excerpt.as_ref().filter(
                |_| matches!(&view.marked, Some(vault::CanvasMatch::Edge(id)) if id == &edge.id),
            );
            let label = div()
                .absolute()
                .left(bounds.left())
                .top(bounds.top())
                .w(bounds.size.width)
                .h(bounds.size.height)
                .text_center()
                .bg(rgb(bg))
                .text_color(rgb(tint))
                .text_sm()
                .truncate();
            stage = stage.child(if let Some(hit) = hit {
                label
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(tint))
                    .bg(rgb(card))
                    .text_color(rgb(ink))
                    .child(search::excerpt(hit, bounds.size.width, light))
            } else {
                label.child(edge.label.clone().unwrap_or_default())
            });
        }
        if let Some(mark) = &view.marked
            && let Some(hit) = &view.excerpt
            && (matches!(mark, vault::CanvasMatch::Node(_)) || hit.location.is_some())
            && view.external.is_none()
        {
            let editable = hit.location.is_some()
                && self.workspace.canvas
                && !view.read_only
                && view.mcp_idle()
                && view.edit.is_none()
                && self.review.is_none()
                && self.move_progress.is_none();
            let reserved = if editable {
                232.
            } else if hit.location.is_some() {
                136.
            } else {
                36.
            };
            stage = stage.child(
                div()
                    .absolute()
                    .bottom_2()
                    .left_2()
                    .right(px(42.))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(card))
                    .text_color(rgb(ink))
                    .border_1()
                    .border_color(rgb(0xa779ff))
                    .text_sm()
                    .truncate()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when_some(hit.location.as_ref(), |d, (line, column, _)| {
                        d.child(
                            div()
                                .flex_none()
                                .text_xs()
                                .text_color(self.accent())
                                .child(format!("{line}:{column}")),
                        )
                    })
                    .when(editable, |d| {
                        let generation = view.generation.clone();
                        let source = view
                            .marked_source()
                            .map(|(mark, span)| (mark.clone(), span));
                        let lang = self.appearance.language;
                        let hint = match (view.find.is_some(), cfg!(target_os = "macos")) {
                            (true, true) => {
                                lang.text("Изменить совпадение · ⌘+Enter", "Edit match · ⌘+Enter")
                            }
                            (true, false) => lang.text(
                                "Изменить совпадение · Ctrl+Enter",
                                "Edit match · Ctrl+Enter",
                            ),
                            _ => lang.text("Изменить выделенный фрагмент", "Edit highlighted text"),
                        };
                        d.child(
                            div()
                                .id("edit-canvas-source")
                                .flex_none()
                                .cursor_pointer()
                                .role(Role::Button)
                                .aria_label(hint)
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                                })
                                .text_color(self.accent())
                                .hover(|d| d.underline())
                                .child(self.appearance.language.text("Изменить", "Edit"))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    if let Some(v) = &s.board
                                        && Arc::ptr_eq(&generation, &v.generation)
                                        && let Some((mark, span)) = &source
                                        && v.marked_source() == Some((mark, span.clone()))
                                    {
                                        s.edit_marked_source(w, cx);
                                    }
                                })),
                        )
                    })
                    .child(search::excerpt(
                        hit,
                        viewport_size.width - px(reserved),
                        light,
                    )),
            );
        }
        stage = view.paint_selection(
            view.paint_ports(view.paint_guides(stage), self.workspace.canvas_options),
        );
        if view.data.nodes.is_empty() {
            stage = stage
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3();
            if let Some(error) = &view.error {
                let viewport = view.bounds.clone();
                let retry = div()
                    .id("reload-canvas")
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(card))
                    .border_1()
                    .border_color(rgb(stroke))
                    .cursor_pointer()
                    .hover(|d| d.border_color(rgb(0xaa86ef)))
                    .child(lang.text("Загрузить снова", "Reload"))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(current) = &s.board
                            && current.error.is_some()
                            && std::rc::Rc::ptr_eq(&current.bounds, &viewport)
                        {
                            s.action(Cmd::Open(current.path.clone()), w, cx);
                        }
                    }));
                #[cfg(all(test, windows))]
                let retry = smoke::toolbar_point(retry, 188515);
                stage = stage
                    .child(div().px_3().text_center().child(error.clone()))
                    .child(retry);
            } else {
                stage = stage.child(if view.pending.is_some() {
                    lang.text("Загрузка холста…", "Loading canvas…")
                } else {
                    lang.text("Пустой холст", "Empty canvas")
                });
            }
        }
        let width = view.bounds.get().size.width;
        let compact = width
            < px(
                if view.selected_node.is_some() || view.selected_edge.is_some() {
                    940.
                } else {
                    780.
                },
            );
        let small = width < px(300.);
        let scroll = view.toolbar_scroll.clone();
        let mut bar = div()
            .id("canvas-toolbar")
            .overflow_x_scroll()
            .track_scroll(&view.toolbar_scroll)
            .occlude()
            .on_scroll(move |e: &ScrollEvent, w, cx| {
                let delta = e.delta.pixel_delta(px(32.));
                if delta.x == px(0.) && delta.y != px(0.) {
                    let offset = scroll.offset();
                    let x = (offset.x + delta.y).clamp(-scroll.max_offset().x, px(0.));
                    if x != offset.x {
                        scroll.set_offset(point(x, px(0.)));
                        w.refresh();
                    }
                    cx.stop_propagation();
                }
            })
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(48.))
            .px(if compact { px(6.) } else { px(16.) })
            .flex()
            .gap(if compact { px(3.) } else { px(12.) })
            .items_center()
            .bg(rgb(card))
            .child(div().flex_1().min_w_0().truncate().child(
                if let Some(e) = view.selected_edge.and_then(|i| view.data.edges.get(i)) {
                    format!(
                        "{} {} · {}",
                        lang.text("Связь", "Connection"),
                        e.id,
                        lang.text("Alt + щелчок для выбора следующей", "Alt + click to cycle")
                    )
                } else if view.read_only && !view.multi.is_empty() {
                    format!(
                        "{} · {}",
                        lang.text("Выбрано", "Selected"),
                        view.multi.len()
                    )
                } else if !view.multi.is_empty() {
                    format!(
                        "{} · {}   {}",
                        lang.text("Выбрано", "Selected"),
                        view.multi.len(),
                        lang.text("Стрелки для перемещения", "Arrow keys to move")
                    )
                } else if let Some(i) = view.selected_node {
                    let title = view.layer_label(i, lang);
                    if view.chosen_layer() == Some(i) {
                        format!("{} · {title}", lang.text("Активный слой", "Active layer"))
                    } else {
                        title
                    }
                } else if view.read_only {
                    format!(
                        "{} · {}",
                        view.path,
                        lang.text(
                            "Стрелки к соседям · Tab по объектам",
                            "Arrow keys to nearby cards · Tab to cycle items"
                        )
                    )
                } else if compact {
                    view.path.clone()
                } else {
                    format!(
                        "{}    ·    {}",
                        view.path,
                        lang.text(
                            "Точка для связи · Край для размера · Shift + щелчок для выделения",
                            "Drag a dot to connect · Edge to resize · Shift + click to select"
                        )
                    )
                },
            ));
        if view.pending.is_none() && view.error.is_none() {
            let scope = Arc::downgrade(&view.generation);
            bar = bar.child(
                div()
                    .id("canvas-search")
                    .role(Role::Button)
                    .aria_label(lang.text("Найти на холсте", "Find in canvas"))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgba(0x88888848)))
                    .child(lang.text("Найти", "Find"))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if s.board
                            .as_ref()
                            .is_some_and(|v| scope.ptr_eq(&Arc::downgrade(&v.generation)))
                        {
                            s.start_canvas_find(w, cx);
                        }
                    })),
            );
            let scope = Arc::downgrade(&view.generation);
            let locked = view.read_only;
            bar = bar.child(
                div()
                    .id("canvas-read-only")
                    .role(Role::Button)
                    .aria_label(if locked {
                        lang.text("Разрешить правки холста", "Allow canvas edits")
                    } else {
                        lang.text("Открыть холст только для чтения", "Make canvas read-only")
                    })
                    .flex_none()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .when(locked, |d| d.bg(rgba(0xa788ec44)))
                    .hover(|d| d.bg(rgba(0x88888848)))
                    .child(if locked {
                        lang.text("✓ Только чтение", "✓ Read-only")
                    } else {
                        lang.text("Только чтение", "Read-only")
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(v) = s.board.as_mut()
                            && scope.ptr_eq(&Arc::downgrade(&v.generation))
                            && v.viewport_ready()
                            && v.read_only == locked
                        {
                            v.set_read_only(!locked);
                            s.view_focus.focus(w, cx);
                            cx.notify();
                        }
                    })),
            );
        }
        if !view.read_only && view.pending.is_none() && view.error.is_none() {
            bar = bar.child(self.object_button(view, edit::Tool::New, compact, cx));
            if width
                >= px(
                    if view.selected_node.is_some() || view.selected_edge.is_some() {
                        820.
                    } else {
                        620.
                    },
                )
            {
                bar = bar
                    .child(self.object_button(view, edit::Tool::Note, compact, cx))
                    .child(self.object_button(view, edit::Tool::Media, compact, cx));
            }
            if view.multi.is_empty()
                && view
                    .selected_node
                    .and_then(|i| view.data.nodes.get(i))
                    .is_some_and(|n| matches!(n.kind, Kind::Group { .. }))
            {
                bar = bar.child(self.object_button(view, edit::Tool::Background, compact, cx));
            }
            if view.selected_node.is_some() || view.selected_edge.is_some() {
                bar = bar.child(self.object_button(view, edit::Tool::Style, compact, cx));
                if view.selected_node.is_some() {
                    bar = bar
                        .child(self.object_button(view, edit::Tool::Arrange, compact, cx))
                        .child(self.object_button(view, edit::Tool::Group, compact, cx))
                        .child(self.object_button(view, edit::Tool::Duplicate, compact, cx));
                }
                if view.selected_edge.is_some() {
                    bar = bar.child(self.object_button(view, edit::Tool::Reverse, compact, cx));
                }
                bar = bar.child(self.object_button(view, edit::Tool::Remove, compact, cx));
            }
        }
        if !view.read_only && width >= px(540.) && view.pending.is_none() && view.error.is_none() {
            for redo in [false, true] {
                if view.steps.available(redo) {
                    bar = bar.child(self.step_button(view, redo, cx));
                }
            }
        }
        if self.workspace.recovery_enabled && view.pending.is_none() && view.error.is_none() {
            bar = bar.child(self.history_open(view, compact, cx));
        }
        let viewport = view.bounds.clone();
        bar = bar.child(
            div()
                .id("canvas-options")
                .flex_none()
                .role(Role::Button)
                .aria_label(lang.text("Настройки холста", "Canvas settings"))
                .px_1()
                .py_1()
                .cursor_pointer()
                .rounded_md()
                .hover(|d| d.bg(rgba(0xa788ec44)))
                .child("⚙")
                .on_click(cx.listener(move |s, _, w, cx| {
                    if let Some(v) = &mut s.board
                        && std::rc::Rc::ptr_eq(&viewport, &v.bounds)
                    {
                        v.arrange = None;
                        v.options_open = !v.options_open || v.help_open || v.png_export.is_some();
                        v.help_open = false;
                        v.png_export = None;
                        s.view_focus.focus(w, cx);
                        cx.notify();
                    }
                })),
        );
        if view.viewport_ready()
            && !view.options_open
            && (view.selected_node.is_some() || view.selected_edge.is_some())
        {
            let viewport = view.bounds.clone();
            bar = bar.child(
                div()
                    .id("canvas-fit-selection")
                    .flex_none()
                    .role(Role::Button)
                    .aria_label("Вместить выделение")
                    .cursor_pointer()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .hover(|d| d.bg(rgba(0xa788ec44)))
                    .tooltip(|w, cx| {
                        gpui_component::tooltip::Tooltip::new("Вместить выделение  Shift+2")
                            .build(w, cx)
                    })
                    .child(if compact {
                        "Выделение"
                    } else {
                        "Вместить выделение"
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(v) = &mut s.board
                            && std::rc::Rc::ptr_eq(&viewport, &v.bounds)
                            && v.frame_selection()
                        {
                            s.view_focus.focus(w, cx);
                            cx.notify();
                        }
                    })),
            );
        }
        let full = ["−", "Вместить  Shift+1", "+", "Закрыть  ×  Esc"];
        let labels = if compact {
            ["−", "Вместить", "+", "×"]
        } else {
            full
        };
        for (i, label) in labels.into_iter().enumerate() {
            let tooltip = [
                "Уменьшить",
                "Вместить  Shift+1",
                "Увеличить",
                "Закрыть  Esc",
            ][i];
            if i == 2 && !small {
                let viewport = view.bounds.clone();
                let percent = view.scale() * 100.;
                let label = if percent < 1. {
                    format!("{percent:.2}%")
                } else {
                    format!("{percent:.0}%")
                };
                bar = bar.child(
                    div()
                        .id("canvas-actual-size")
                        .flex_none()
                        .role(Role::Button)
                        .aria_label(format!("Текущий масштаб {label} · Вернуть 100%"))
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new("Масштаб 100%").build(w, cx)
                        })
                        .text_xs()
                        .px_1()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgba(0xa788ec44)))
                        .child(label)
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(v) = &mut s.board
                                && std::rc::Rc::ptr_eq(&viewport, &v.bounds)
                                && v.viewport_ready()
                            {
                                v.magnify(1. / v.scale(), Default::default());
                                s.view_focus.focus(w, cx);
                                cx.notify();
                            }
                        })),
                );
            }
            let control = current.clone();
            bar = bar.child(
                div()
                    .id(("board-control", i))
                    .flex_none()
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tooltip).build(w, cx)
                    })
                    .px(if small { px(4.) } else { px(8.) })
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgba(0xa788ec44)))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if !control(s) {
                            return;
                        }
                        if i == 3 {
                            s.close_board(w, cx)
                        } else if let Some(v) = &mut s.board {
                            if i == 1 {
                                v.fit()
                            } else {
                                v.magnify(if i == 0 { 0.8 } else { 1.25 }, Default::default())
                            }
                            cx.notify()
                        }
                    })),
            )
        }
        #[cfg(all(test, windows))]
        if (if pending {
            view.zoom > 1.
        } else {
            view.bounds.get().size.width > px(0.)
        }) && view.data.edges.len() == 6000
        {
            stage = stage.child(
                canvas(|_, _, _| {}, |_, _, _, _| smoke::canvas_hits::painted())
                    .absolute()
                    .inset_0(),
            );
        }
        let search_drop = current.clone();
        stage = stage.child(self.canvas_help_button(view, cx));
        div()
            .id("board-view")
            .on_drop(
                cx.listener(move |s, drag: &search_panel::SearchCards, w, cx| {
                    if !search_drop(s) {
                        return;
                    }
                    cx.stop_propagation();
                    s.place_search_cards(
                        drag,
                        None,
                        Some(w.bounds().origin + w.mouse_position()),
                        w,
                        cx,
                    );
                }),
            )
            .on_drop(
                cx.listener(move |s, drag: &tree_selection::FileDrag, w, cx| {
                    if !current(s) {
                        return;
                    }
                    let Some(v) = s.board.as_ref() else { return };
                    if v.read_only || v.nudge_preview().is_some() {
                        return;
                    }
                    let pos = w.mouse_position() - v.bounds.get().origin;
                    if pos.y < px(48.) {
                        return;
                    }
                    cx.stop_propagation();
                    if let Some(paths) = s.canvas_drop_paths(drag, cx) {
                        s.drop_canvas_files(paths, pos, w, cx);
                    }
                }),
            )
            .absolute()
            .inset_0()
            .occlude()
            .text_color(rgb(ink))
            .child(self.canvas_menu(stage, view, cx))
            .child(
                if view.find.is_some()
                    && self
                        .board
                        .as_ref()
                        .is_some_and(|v| Arc::ptr_eq(&v.generation, &view.generation))
                {
                    self.canvas_find_bar(view, cx)
                } else {
                    bar.into_any_element()
                },
            )
            .when_some(
                view.arrange.as_ref().filter(|_| {
                    view.selected_node.is_some() && view.edit.is_none() && view.history.is_none()
                }),
                |d, menu| d.child(self.arrange_panel(view, menu, cx)),
            )
            .when(view.options_open, |d| {
                d.child(self.canvas_options(view, cx))
            })
            .when_some(view.nudge_preview(), |d, (draft, next)| {
                d.child(self.nudge_panel(view, draft.geometry(), next, cx))
            })
            .when_some(view.external.clone(), |d, message| {
                d.child(
                    div()
                        .absolute()
                        .bottom_2()
                        .left_2()
                        .right_2()
                        .bg(self.panel())
                        .text_color(self.accent())
                        .p_2()
                        .child(message),
                )
            })
            .when_some(view.group_jump.as_ref(), |d, p| {
                d.child(self.group_jump_panel(view, p, cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, Side, anchor, color, control_point, cubic, point, px, size};
    #[test]
    fn overview_preserves_marked_labels_and_curve_accuracy() {
        let p = |x, y| point(px(x), px(y));
        assert!(super::show_label(0.1, p(6., 4.), true));
        assert!(!super::show_label(0.1, p(6., 4.), false));
        assert!(super::show_label(0.1, p(-112., 4.), false));
        assert!(super::show_label(1., p(6., 4.), false));
        assert_eq!(
            super::curve_steps([p(0., 0.), p(1., 0.), p(2., 0.), p(3., 0.)]),
            1
        );
        let curve = [p(0., 0.), p(12., 35.), p(30., -20.), p(50., 0.)];
        let count = super::curve_steps(curve);
        assert!(count < 24);
        for i in 0..count {
            let at = |t: f32| cubic(curve, (i as f32 + t) / count as f32);
            let err = at(0.5) - (at(0.) + at(1.)) * 0.5;
            assert!(f32::from(err.x).hypot(f32::from(err.y)) <= 0.5);
        }
    }
    #[test]
    fn curves_crossing_viewport_or_showing_labels_are_kept() {
        let space = size(px(600.), px(400.));
        let p = |x| point(px(x), px(60.));
        assert!(super::curve_visible(
            &[p(-200.), p(-100.), p(700.), p(800.)],
            space
        ));
        assert!(super::curve_visible(
            &[p(-200.), p(300.), p(300.), p(-200.)],
            space
        ));
        assert!(super::curve_visible(&[p(-44.); 4], space));
        assert!(!super::curve_visible(&[p(-90.); 4], space));
        assert!(!super::curve_visible(&[p(690.); 4], space));
    }
    #[test]
    fn tiled_background_is_bounded_and_scales() {
        let space = size(px(301.), px(150.));
        assert_eq!(
            super::tile_grid(space, [100, 50], 1.),
            Some((4, 3, size(px(100.), px(50.))))
        );
        assert_eq!(
            super::tile_grid(space, [100, 50], 2.),
            Some((2, 2, size(px(200.), px(100.))))
        );
        assert!(super::tile_grid(space, [1, 1], 1.).is_none());
        assert!(super::tile_grid(space, [1, 1], 0.1).is_none());
    }
    #[test]
    fn anchors_curves_and_colors() {
        let r = Bounds::new(point(px(-140.), px(-60.)), size(px(280.), px(120.)));
        let top = point(px(0.), px(-60.));
        let right = point(px(140.), px(0.));
        assert_eq!(anchor(r, right, Some(Side::Top)), top);
        assert_eq!(anchor(r, right, None), right);
        let b = control_point(top, r.center(), 40.);
        assert_eq!(b, point(px(0.), px(-100.)));
        let c = control_point(right, r.center(), 40.);
        let curve = [top, b, c, right];
        assert_eq!(cubic(curve, 0.), top);
        assert_eq!(cubic(curve, 1.), right);
        assert_eq!(cubic(curve, 0.5), point(px(85.), px(-45.)));
        assert_eq!(color(Some("#F0a488"), 0), 0xf0a488);
        assert_eq!(color(Some("6"), 0), 0xa879eb);
        assert_eq!(color(Some("bad"), 42), 42);
    }
}
