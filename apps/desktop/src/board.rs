use super::*;
mod edit;
mod geometry;
mod history;
#[cfg(test)]
pub(crate) mod limits;
mod wire;
use vault::board::{Board, End, Kind, Node, Side};

#[derive(Default)]
pub(super) struct View {
    history: Option<history::History>,
    edit: Option<edit::Edit>,
    pub(super) pending: Option<Task<()>>,
    pub(super) error: Option<String>,
    pub path: String,
    pub images: Arc<Vec<String>>,
    pub data: Board,
    pub previews: std::collections::HashMap<String, vault::ReadingLine>,
    pub bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    pub(super) marked: Option<vault::CanvasMatch>,
    center: Point<Pixels>,
    extent: Size<Pixels>,
    pan: Point<Pixels>,
    pub(super) zoom: f32,
    wire: Option<wire::Wire>,
    hot_node: Option<usize>,
    selected_edge: Option<usize>,
    selected_node: Option<usize>,
    gesture: Option<geometry::Gesture>,
    camera: Option<(Point<Pixels>, f32)>,
    drag: Option<(Point<Pixels>, Point<Pixels>)>,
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
fn anchor(r: Bounds<Pixels>, other: Point<Pixels>, side: Option<Side>) -> Point<Pixels> {
    let c = r.center();
    let d = other - c;
    let side = side.unwrap_or_else(|| {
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
    });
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
    let p = anchor(a, b.center(), from);
    let q = anchor(b, a.center(), to.or_else(|| same.then_some(Side::Top)));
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
                        target.previews = ready.previews;
                    }
                    Err(error) => target.error = Some(error),
                }
                if update_status {
                    desk.status = target.summary();
                }
                cx.notify()
            });
        }));
        view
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
    path: String,
    data: Board,
    images: Arc<Vec<String>>,
    previews: std::collections::HashMap<String, vault::ReadingLine>,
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
        let previews = vault.board_cards(&path, &data);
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
        Ok(Self {
            previews,
            path,
            images: Arc::new(images),
            data,
            bounds,
        })
    }
    fn into_view(self) -> View {
        let Self {
            path,
            data,
            images,
            previews,
            bounds,
        } = self;
        View {
            pending: None,
            error: None,
            path,
            data,
            images,
            previews,
            bounds: Default::default(),
            marked: None,
            history: None,
            edit: None,
            center: bounds.center(),
            extent: bounds.size,
            pan: Default::default(),
            zoom: 1.,
            drag: None,
            gesture: None,
            wire: None,
            hot_node: None,
            selected_edge: None,
            selected_node: None,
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
    pub(super) fn fit(&mut self) {
        self.marked = None;
        self.zoom = 1.;
        self.pan = Default::default();
        self.drag = None;
        self.gesture = None;
        self.wire = None;
        self.hot_node = None;
        self.selected_edge = None;
        self.selected_node = None;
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
            Cmd::StopRecording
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
                | Cmd::Close
                | Cmd::Reopen
                | Cmd::CloseWindow
                | Cmd::CloseWithoutLayout
                | Cmd::DismissLayoutError
                | Cmd::ToggleLeft
                | Cmd::RevealTree
                | Cmd::Page(_)
                | Cmd::Collapse(_)
                | Cmd::Graph(false)
                | Cmd::ResumeGraph
                | Cmd::New
                | Cmd::NewFolder
                | Cmd::NewCanvas
                | Cmd::NewBase
                | Cmd::Folder
                | Cmd::Save
                | Cmd::Quick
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
        }
        states
    }
    pub(super) fn leave_board(&mut self) {
        self.empty_tabs.fill(false);
        self.web.leave();
        self.pdf.leave();
        if self.board.is_some() {
            self.boards = self.board_states();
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
        let Some(target) = v.marked.as_ref() else {
            return;
        };
        let node = |id: &str| v.data.index.get(id).map(|&i| rect(&v.data.nodes[i]));
        let area = match target {
            vault::CanvasMatch::Node(id) => node(id),
            vault::CanvasMatch::Edge(id) => v
                .data
                .edges
                .iter()
                .find(|e| &e.id == id)
                .and_then(|e| Some(node(&e.from_node)?.union(&node(&e.to_node)?))),
        };
        if let Some(area) = area {
            v.zoom = 1.;
            let size = v.bounds.get().size;
            let k = (f32::from(size.width - px(96.)) / f32::from(area.size.width))
                .min(f32::from(size.height - px(144.)) / f32::from(area.size.height))
                .clamp(0.01, 1.);
            v.zoom = (k / v.scale()).clamp(0.1, 128.);
            v.pan = (v.center - area.center()) * v.scale();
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
        if !self.workspace.search_enabled || self.jump_busy(cx) {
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
            let data = vault.board_for_hit(&path, &hit)?;
            Prepared::new(path, data, &vault).map(|p| (p, hit.canvas))
        });
        self.defer_hit(task, w, cx, move |result, s, w, cx| {
            if !s.workspace.search_enabled
                || !s.workspace.canvas
                || generation.is_some_and(|(pane, token)| {
                    !s.blocks_mut(pane).is_some_and(|b| token.ptr_eq(&b.token()))
                })
            {
                return;
            }
            let (prepared, marked) = match result {
                Ok(pair) => pair,
                Err(error) => {
                    s.status = error;
                    cx.notify();
                    return;
                }
            };
            if let Some(pane) = source
                && !s.focus_reader(pane, w, cx)
            {
                return;
            }
            let mut view = prepared.into_view();
            view.marked = marked;
            s.dispatch(
                Cmd::Open(view.path.clone()),
                Some(PreparedOpen::Canvas(Box::new(view))),
                w,
                cx,
            );
        });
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
        } else {
            self.boards.push(vault::BoardState {
                path: view.path.clone(),
                active: true,
                pan: [0.; 2],
                zoom: 1.,
            });
        }
        self.status = view.summary();
        self.visit_document(&view.path);
        self.board = Some(view);
        self.view_focus.focus(w, cx);
        cx.notify()
    }
    pub(super) fn close_board(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.file_host.is_some() {
            w.remove_window();
            return;
        }
        if self.close_shared(w, cx) {
            return;
        }
        self.close_linked_file(cx);
        if let Some(state) = self.board_states().into_iter().find(|b| b.active) {
            self.remember_closed(reopen::Closed::Canvas(state));
        }
        if let Some(view) = self.board.take() {
            self.boards.retain(|b| b.path != view.path);
            self.file_slots.retain(|(p, _)| p != &view.path);
            if self.after_file_close(w, cx) {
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
        if let Some(pic) = view
            .previews
            .get(&n.id)
            .and_then(|line| line.picture.as_ref())
        {
            self.show_picture(Some(pic.path.clone()), w, cx);
            return;
        }
        if let Kind::Link { url } = &n.kind {
            let url = url.clone();
            self.open_web(&url, w, cx);
            return;
        }
        if let Kind::File {
            file,
            subpath: Some(fragment),
        } = &n.kind
            && self.v.local_media(file) == Some(vault::LocalMedia::Pdf)
        {
            match vault::PdfTarget::new(file.clone()).fragment(fragment) {
                Ok(t) => self.open_pdf(t, w, cx),
                Err(e) => {
                    self.status = e;
                    cx.notify()
                }
            }
            return;
        }
        if let Kind::File {
            file,
            subpath: None,
        } = &n.kind
            && self.v.local_media(file).is_some()
        {
            self.action(Cmd::Open(file.clone()), w, cx);
            return;
        }
        if let Kind::File { file, subpath } = &n.kind
            && self.v.is_base(file)
        {
            let path = file.clone();
            let part = subpath.clone().unwrap_or_default();
            self.show_base_link(path, &part, w, cx);
            return;
        }
        if let Kind::File { file, subpath } = &n.kind
            && file.to_ascii_lowercase().ends_with(".md")
        {
            let cmd = Cmd::Follow(
                file.clone(),
                format!("{file}{}", subpath.as_deref().unwrap_or_default()),
            );
            self.action(cmd, w, cx)
        }
    }
    fn card_text(
        &self,
        view: &View,
        node: &Node,
        line: &vault::ReadingLine,
        cx: &Context<Self>,
    ) -> AnyElement {
        let text = self.styled_range(line, 0..line.text.len());
        if line.spans.is_empty() {
            return text.into_any_element();
        }
        let layout = text.layout().clone();
        #[cfg(all(test, windows))]
        if node.id == "card-link" || node.id == "note-link" {
            smoke::canvas_hits::remember_link(&node.id, layout.clone(), line.spans[0].0.start);
        }
        let spans = line.spans.clone();
        let hit = move |p| {
            let index = layout.index_for_position(p).ok()?;
            spans.iter().find_map(|(range, action)| {
                let vault::Inline::Link { from, target } = action else {
                    return None;
                };
                range
                    .contains(&index)
                    .then(|| (range.start, from.clone(), target.clone()))
            })
        };
        let hover = hit.clone();
        let bounds = view.bounds.clone();
        let id = node.id.clone();
        div()
            .relative()
            .child(text)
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
                    let Some(v) = s
                        .board
                        .as_mut()
                        .filter(|v| std::rc::Rc::ptr_eq(&v.bounds, &bounds))
                    else {
                        return;
                    };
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
                    let Some((index, from, target)) = hit(e.position) else {
                        return;
                    };
                    // A link in a file card takes precedence over opening the card itself.
                    v.drag = None;
                    v.gesture = None;
                    cx.stop_propagation();
                    if hit(start).is_some_and(|(i, _, _)| i == index) {
                        s.action(Cmd::Link(from, target), w, cx);
                    }
                }),
            )
            .into_any_element()
    }
    pub(super) fn board_view(&self, view: &View, cx: &Context<Self>) -> impl IntoElement {
        let light = self.appearance.light;
        let bg = if light { 0xf6f5f8 } else { 0x19181d };
        let card = if light { 0xffffff } else { 0x26252c };
        let ink = if light { 0x292733 } else { 0xe8e5ee };
        let stroke = if light { 0x898597 } else { 0x91899f };
        let drag_viewport = view.bounds.clone();
        let mut stage = div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .bg(rgb(bg))
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                if let Some(v) = &mut s.board {
                    if v.drag.is_some() || v.wire.is_some() {
                        return;
                    }
                    v.magnify(
                        (f32::from(e.delta.pixel_delta(px(24.)).y) * 0.004).exp(),
                        e.position - v.bounds.get().origin - middle(v),
                    );
                    cx.notify()
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, e: &MouseDownEvent, w, cx| {
                    if s.edit_card_at(e.position, w, cx) {
                        cx.stop_propagation()
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, w, cx| {
                    if !e.modifiers.alt && e.click_count == 2 && s.edit_card_at(e.position, w, cx) {
                        cx.stop_propagation();
                        return;
                    }
                    s.view_focus.focus(w, cx);
                    if let Some(v) = &mut s.board {
                        if v.start_wire(e) {
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        v.begin_drag(e)
                    }
                }),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                if let Some(v) = &mut s.board {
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
                    if v.gesture.is_some() {
                        v.update_drag(e.position - start)
                    } else {
                        v.pan = pan + (e.position - start);
                    }
                    cx.notify()
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, w, cx| {
                    let Some(v) = s.board.as_mut() else { return };
                    if v.wire.is_some() {
                        match v.end_wire(e.position) {
                            Some(Ok(connection)) => s.review_connection(connection, w, cx),
                            Some(Err(error)) => s.status = error,
                            None => {}
                        }
                        cx.notify();
                        return;
                    }
                    if let Some((start, _)) = v.drag.take() {
                        let d = e.position - start;
                        v.update_drag(d);
                        if let Some((draft, next)) = v.finish_drag() {
                            s.review_geometry(draft, next, w, cx);
                        } else if d.x.abs() + d.y.abs() < px(5.) {
                            let p = e.position - v.bounds.get().origin;
                            let empty = !v.data.nodes.iter().any(|n| v.screen(n).contains(&p));
                            v.selected_edge = v.edge_at(p, empty, e.modifiers.alt);
                            v.marked = None;
                            v.selected_node = if v.selected_edge.is_none() {
                                v.data.nodes.iter().rposition(|n| v.screen(n).contains(&p))
                            } else {
                                None
                            };
                            if v.selected_edge.is_none() {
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
                    if let Some(v) = &mut s.board
                        && std::rc::Rc::ptr_eq(&v.bounds, &drag_viewport)
                        && (v.drag.take().is_some() || v.wire.is_some())
                    {
                        v.gesture = None;
                        v.wire = None;
                        cx.notify()
                    }
                }),
            );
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
            let delta = curve[3] - curve[0];
            if !curve_visible(&curve, viewport_size) {
                continue;
            }
            let marked = view.selected_edge == Some(edge_index)
                || matches!(&view.marked,Some(vault::CanvasMatch::Edge(id)) if id==&edge.id);
            let tint = if marked {
                0xa779ff
            } else {
                color(edge.color.as_deref(), stroke)
            };
            let line = (curve, edge.from_end, edge.to_end, tint);
            if marked {
                marked_line = Some(line)
            } else {
                lines.push(line)
            }
            if let Some(label) = &edge.label
                && !label.is_empty()
                && show_label(k, delta, marked)
            {
                let item = (cubic(curve, 0.5), label.clone(), tint);
                if marked {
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
        let step = 24. * 2f32.powf(view.scale().log2().rem_euclid(1.));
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
                    while x < f32::from(bounds.size.width) {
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
        let mut tile_budget = 1024;
        for (n, r) in view.data.nodes.iter().zip(rects) {
            if r.right() < px(0.)
                || r.bottom() < px(0.)
                || r.left() > view.bounds.get().size.width
                || r.top() > view.bounds.get().size.height
            {
                continue;
            }
            let tint = if view
                .selected_node
                .is_some_and(|i| view.data.nodes[i].id == n.id)
                || matches!(&view.marked,Some(vault::CanvasMatch::Node(id)) if id==&n.id)
            {
                0xa779ff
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
                || matches!(&n.kind,Kind::File{file,..} if self.v.is_base(file)||file.to_ascii_lowercase().ends_with(".md"));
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
            if clickable {
                node = node
                    .cursor_pointer()
                    .hover(|d| d.border_color(rgb(0xaa86ef)))
            }
            let preview = view.previews.get(&n.id).filter(|p| !p.text.is_empty());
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
                    content = content.child(self.card_text(view, n, line, cx));
                }
                node = node.child(content);
            }
            if r.size.width >= px(32.) && r.size.height >= px(32.) {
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
            }
            stage = stage.child(node);
        }
        for (p, text, tint) in labels {
            stage = stage.child(
                div()
                    .absolute()
                    .left(p.x - px(48.))
                    .top(p.y - px(11.))
                    .w(px(96.))
                    .text_center()
                    .bg(rgb(bg))
                    .text_color(rgb(tint))
                    .text_sm()
                    .truncate()
                    .child(text),
            )
        }
        stage = view.paint_ports(stage);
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
                    .child("Загрузить снова")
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
                    "Загрузка холста…"
                } else {
                    "Пустой холст"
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
        let mut bar = div()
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
                    format!("Связь {} · Alt + щелчок для выбора следующей", e.id)
                } else if compact {
                    view.path.clone()
                } else {
                    format!(
                        "{}    ·    Точка для связи · Угол для размера · Shift для сдвига",
                        view.path
                    )
                },
            ));
        if view.pending.is_none() && view.error.is_none() {
            bar = bar.child(self.object_button(view, edit::Tool::New, compact, cx));
            if view
                .selected_node
                .and_then(|i| view.data.nodes.get(i))
                .is_some_and(|n| matches!(n.kind, Kind::Group { .. }))
            {
                bar = bar.child(self.object_button(view, edit::Tool::Background, compact, cx));
            }
            if view.selected_node.is_some() || view.selected_edge.is_some() {
                bar = bar
                    .child(self.object_button(view, edit::Tool::Style, compact, cx))
                    .child(self.object_button(view, edit::Tool::Remove, compact, cx));
            }
        }
        if self.workspace.recovery_enabled && view.pending.is_none() && view.error.is_none() {
            bar = bar.child(self.history_open(view, compact, cx));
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
        div()
            .id("board-view")
            .absolute()
            .inset_0()
            .occlude()
            .text_color(rgb(ink))
            .child(stage)
            .child(bar)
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
