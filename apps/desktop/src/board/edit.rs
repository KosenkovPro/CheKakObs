use super::*;
use vault::quick::CardFiles;

mod files;
mod live;
mod menu;
pub(crate) use self::live::LiveReview;
mod placements;
use files::Choices;
use gpui_component::input::{Textarea, TextareaState};
use vault::board::{
    BackgroundDraft, BackgroundMode, CardDraft, CardPlan, Geometry, NewCard, ObjectDraft,
};

#[derive(Clone, Copy)]
pub(super) enum Tool {
    New,
    Duplicate,
    Group,
    Arrange,
    Note,
    Media,
    Background,
    Style,
    Reverse,
    ExtractNote { update_links: bool },
    InlineNote { update_links: bool },
    AutoSides { from: bool, to: bool },
    Remove,
}
const WIRE_ITEMS: [(&str, &str, &str, Action); 6] = [
    (
        "text",
        "Текстовая карточка",
        "Text card",
        Action::Kind(NewCard::Text),
    ),
    (
        "notes",
        "Заметка из хранилища",
        "Note from vault",
        Action::Files(CardFiles::Notes),
    ),
    (
        "media",
        "Медиа или PDF",
        "Media or PDF",
        Action::Files(CardFiles::Media),
    ),
    (
        "link",
        "Веб-ссылка",
        "Web link",
        Action::Kind(NewCard::Link),
    ),
    ("group", "Группа", "Group", Action::Kind(NewCard::Group)),
    ("cancel", "Отмена", "Cancel", Action::Cancel),
];
enum Draft {
    ReplaceMatches {
        current: Option<usize>,
        path: String,
        rev: String,
        patches: Vec<vault::board::CanvasTextPatch>,
        count: usize,
    },
    Target(vault::board::TargetDraft),
    ExtractNote(CardDraft, bool),
    InlineNote(vault::board::TargetDraft, bool),
    Cut(CardDraft),
    Paste {
        path: String,
        rev: String,
        clip: String,
        x: i32,
        y: i32,
    },
    Arrange(&'static str, vault::board::ArrangementDraft),
    Background(BackgroundDraft),
    Style(vault::board::StyleDraft),
    Object(ObjectDraft),
    Connection(vault::board::Connection),
    Card(CardDraft),
    Task(CardDraft, vault::board::CardTasks, usize, bool),
    Duplicate(CardDraft),
    Edge(vault::board::EdgeDraft),
}
impl Draft {
    fn id(&self) -> &str {
        match self {
            Self::ReplaceMatches { .. } | Self::Paste { .. } | Self::Arrange(_, _) => "",
            Self::InlineNote(d, _) | Self::Target(d) => d.id(),
            Self::Background(d) => d.id(),
            Self::Style(d) => d.id(),
            Self::Object(d) => d.id(),
            Self::Task(c, ..)
            | Self::ExtractNote(c, _)
            | Self::Cut(c)
            | Self::Card(c)
            | Self::Duplicate(c) => c.id(),
            Self::Edge(e) => e.id(),
            Self::Connection(c) => c.id(),
        }
    }
    fn text(&self) -> &str {
        match self {
            Self::InlineNote(d, _) | Self::Target(d) => d.value(),
            Self::Background(d) => d.image(),
            Self::Style(d) => d.color(),
            Self::ExtractNote(..)
            | Self::Cut(_)
            | Self::ReplaceMatches { .. }
            | Self::Paste { .. }
            | Self::Object(_)
            | Self::Duplicate(_)
            | Self::Arrange(_, _) => "",
            Self::Task(c, _, line, _) => c.text().lines().nth(line - 1).unwrap_or(""),
            Self::Card(c) => c.text(),
            Self::Edge(e) => e.text(),
            Self::Connection(c) => c.before(),
        }
    }
    fn removing(&self) -> bool {
        matches!(self, Self::Cut(_)) || matches!(self,Self::Object(d) if d.removing())
    }
    fn wrapped_extra(&self) -> Option<usize> {
        match self {
            Self::Object(d) => d.wrapped_extra(),
            _ => None,
        }
    }
    fn creating(&self) -> bool {
        matches!(self,Self::Object(d) if !d.removing())
    }
    fn is_group(&self) -> bool {
        matches!(self,Self::Card(c) if c.is_group())
    }
    fn is_edge(&self) -> bool {
        matches!(self, Self::Edge(_))
    }
}
impl View {
    pub(crate) fn tag_input(&self, cx: &App) -> Option<crate::wiki::CanvasInput> {
        let edit = self.edit.as_ref()?;
        if self.external.is_some() || self.read_only || edit.geometry.is_some() {
            return None;
        }
        let target = match edit.draft.as_ref() {
            Draft::Card(card) => Some(vault::CanvasMatch::Node(card.id().to_owned())),
            Draft::Edge(edge) => Some(vault::CanvasMatch::Edge(edge.id().to_owned())),
            Draft::Object(object)
                if !object.removing()
                    && !object.files()
                    && matches!(edit.kind, NewCard::Text | NewCard::Group) =>
            {
                None
            }
            _ => return None,
        };
        let text = edit.input.as_ref()?.read(cx).committed_text();
        let original = edit.draft.text();
        if text == original
            || (original.contains("\r\n") && text == original.replace("\r\n", "\n").as_str())
        {
            return None;
        }
        Some(crate::wiki::CanvasInput {
            path: self.path.clone(),
            revision: self.data.file_revision().to_owned(),
            target,
            text: text.clone(),
        })
    }

    pub(super) fn file_drop_geometry(&self, p: Point<Pixels>, opts: Options) -> Geometry {
        let world = self.center + (p - middle(self) - self.pan) * (1. / self.scale());
        Geometry {
            x: opts.align((f32::from(world.x) - 130.).round() as i32),
            y: opts.align((f32::from(world.y) - 70.).round() as i32),
            width: 260,
            height: 140,
        }
    }

    pub(super) fn edge_at(&self, p: Point<Pixels>, lines: bool, cycle: bool) -> Option<usize> {
        // Labels precede strokes. Keep a deterministic order when multiple edges coincide.
        let mut hits = Vec::new();
        for (index, edge) in self.data.edges.iter().enumerate().rev() {
            let a = self.screen(&self.data.nodes[self.data.index[&edge.from_node]]);
            let b = self.screen(&self.data.nodes[self.data.index[&edge.to_node]]);
            let curve = edge_curve(a, b, edge);
            if !curve_visible(&curve, self.bounds.get().size) {
                continue;
            }
            let marked = matches!(&self.marked,Some(vault::CanvasMatch::Edge(id)) if id==&edge.id);
            if self
                .label_bounds(index, curve)
                .is_some_and(|r| r.contains(&p))
            {
                hits.push((index, if marked { -2.0 } else { -1.0 }));
                continue;
            }
            if !lines {
                continue;
            }
            let mut best = 6.0f32;
            let steps = curve_steps(curve);
            let mut last = curve[0];
            for i in 1..=steps {
                let next = cubic(curve, i as f32 / steps as f32);
                let d = next - last;
                let v = p - last;
                let dot = |a: Point<Pixels>, b: Point<Pixels>| {
                    f32::from(a.x) * f32::from(b.x) + f32::from(a.y) * f32::from(b.y)
                };
                let t = (dot(d, v) / dot(d, d).max(f32::EPSILON)).clamp(0., 1.);
                let diff = v - d * t;
                let distance = dot(diff, diff).sqrt();
                best = best.min(distance);
                last = next;
            }
            if best < 6.0 {
                hits.push((index, best))
            }
        }
        hits.sort_by(|a, b| a.1.total_cmp(&b.1));
        if let Some(selected) = self.selected_edge
            && let Some(i) = hits.iter().position(|(id, _)| *id == selected)
        {
            if cycle {
                return Some(hits[(i + 1) % hits.len()].0);
            }
            // Opening the label editor after cycling must target the chosen edge.
            return Some(selected);
        }
        hits.first().map(|(i, _)| *i)
    }
}
struct Sample {
    image: Arc<RenderImage>,
    natural: [u32; 2],
}
pub(super) struct Edit {
    menu: Option<usize>,
    mode: BackgroundMode,
    sample: Option<Entity<Sample>>,
    _watch: Option<Subscription>,
    draft: Arc<Draft>,
    ends: Option<[bool; 2]>,
    kind: NewCard,
    choices: Choices,
    picked_fragment: Option<(SharedString, String, String)>,
    input: Option<Entity<TextareaState>>,
    geometry: Option<Geometry>,
    pending: bool,
    plan: Option<CardPlan>,
    stage: Arc<()>,
    fragment: Option<Entity<TextareaState>>,
    submitted: Option<(SharedString, SharedString)>,
    replacement_page: usize,
    field_page: usize,
    placement_start: usize,
    placement_json: bool,
    layout: Option<placements::Layout>,
    pub(super) reviewed: bool,
    error: Option<String>,
}
impl Edit {
    fn composing(&self, cx: &App) -> bool {
        self.input
            .iter()
            .chain(self.fragment.iter().filter(|_| self.kind == NewCard::File))
            .any(|field| field.read(cx).is_composing())
    }
    // These edits open directly in review. File placement has its own page controls.
    fn review_only(&self) -> bool {
        if self.input.is_some() {
            return false;
        }
        match self.draft.as_ref() {
            Draft::Object(d) => d.removing(),
            Draft::Card(_) => self.geometry.is_some(),
            Draft::InlineNote(..)
            | Draft::Cut(_)
            | Draft::Paste { .. }
            | Draft::Duplicate(_)
            | Draft::Arrange(..)
            | Draft::Connection(_)
            | Draft::Task(..) => true,
            _ => false,
        }
    }

    fn replacement_review(&self) -> Option<(usize, &str)> {
        if !self.review_only()
            && !matches!(
                self.draft.as_ref(),
                Draft::ReplaceMatches { .. } | Draft::ExtractNote(..)
            )
        {
            return None;
        }
        let text = self.plan.as_ref()?.token();
        const SIZE: usize = 8192;
        let pages = text.len().div_ceil(SIZE);
        let at = self.replacement_page * SIZE;
        let start = text.floor_char_boundary(at);
        let end = text.floor_char_boundary((at + SIZE).min(text.len()));
        Some((pages, &text[start..end]))
    }

    fn values(&self, cx: &App) -> Option<(SharedString, SharedString)> {
        let text = self.input.as_ref()?.read(cx).value();
        let fragment = self
            .fragment
            .as_ref()
            .filter(|_| self.kind == NewCard::File)
            .map(|field| field.read(cx).value())
            .unwrap_or_default();
        Some((text, fragment))
    }
}
#[derive(Clone, Copy)]
enum Action {
    Mode(BackgroundMode),
    Tint(&'static str),
    Arrows([bool; 2]),
    Kind(NewCard),
    Files(CardFiles),
    Fragments(bool),
    Page(bool),
    ReplacementPage(usize),
    FieldPage(usize),
    PlacementPage(usize),
    ShiftFiles(placements::Shift),
    ReflowFiles(usize),
    PlacementJson,
    Cancel,
    Preview,
    Back,
    Review,
    Save,
}

#[cfg(all(test, windows))]
impl View {
    pub(crate) fn object_preview(&self) -> Option<&str> {
        Some(self.edit.as_ref()?.plan.as_ref()?.token())
    }
    pub(crate) fn card_input(&self) -> Option<Entity<TextareaState>> {
        self.edit.as_ref()?.input.clone()
    }
    pub(crate) fn card_error(&self) -> Option<&str> {
        self.edit.as_ref()?.error.as_deref()
    }
}

impl Desk {
    pub(crate) fn pending_canvas_path(&self, cx: &App) -> Option<&str> {
        let v = self.board.as_ref()?;
        (v.gesture.is_some() || v.wire.is_some() || v.edit.is_some() || v.find_composing(cx))
            .then_some(v.path.as_str())
    }

    pub(crate) fn guard_board_edit(&mut self, cx: &mut Context<Self>) -> bool {
        let lang = self.appearance.language;
        if self.board.as_ref().is_some_and(|v| v.find_composing(cx)) {
            self.status = lang
                .text(
                    "Завершите ввод в поиске по холсту",
                    "Finish composing the Canvas search query",
                )
                .into();
            cx.notify();
            return false;
        }
        if let Some(view) = &self.board
            && (view.gesture.is_some() || view.wire.is_some())
        {
            self.status = if view.wire.is_some() {
                lang.text(
                    "Завершите соединение карточек или нажмите Esc",
                    "Finish connecting the cards or press Esc",
                )
            } else {
                lang.text(
                    "Завершите изменение карточек или нажмите Esc",
                    "Finish changing the cards or press Esc",
                )
            }
            .into();
            cx.notify();
            return false;
        }
        let Some(edit) = self.board.as_mut().and_then(|v| v.edit.as_mut()) else {
            return true;
        };
        edit.error.get_or_insert_with(|| {
            lang.text(
                "Завершите или отмените правку холста, чтобы продолжить.",
                "Finish or cancel the Canvas edit to continue.",
            )
            .into()
        });
        cx.notify();
        false
    }

    pub(super) fn edit_card_at(
        &mut self,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = &mut self.board else {
            return false;
        };
        if view.read_only
            || !self.workspace.canvas
            || view.edit.is_some()
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return false;
        }
        let p = position - view.bounds.get().origin;
        let node = view
            .data
            .nodes
            .iter()
            .rev()
            .find(|n| view.screen(n).contains(&p));
        let draft = if let Some(index) = view.edge_at(p, node.is_none(), false) {
            let edge = &view.data.edges[index];
            view.data.edge_draft(&view.path, &edge.id).map(Draft::Edge)
        } else {
            node.and_then(|n| view.data.card_draft(&view.path, &n.id))
                .map(Draft::Card)
        };
        let Some(draft) = draft else {
            if let Some(n) = node {
                let i = view.data.index[&n.id];
                view.set_nodes([i].into());
                self.view_focus.focus(w, cx);
                cx.notify();
                return true;
            }
            return self.new_canvas_card(Some(p), w, cx);
        };
        self.open_card_input(draft, w, cx);
        true
    }
    pub(super) fn edit_marked_source(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.board.as_ref() else {
            return;
        };
        if view.read_only
            || !view.mcp_idle()
            || !self.workspace.canvas
            || self.review.is_some()
            || self.move_progress.is_some()
            || view.edit.is_some()
        {
            return;
        }
        let Some((target, span)) = view.marked_source() else {
            return;
        };
        let draft = match target {
            vault::CanvasMatch::Node(id) => view.data.card_draft(&view.path, id).map(Draft::Card),
            vault::CanvasMatch::Edge(id) => view.data.edge_draft(&view.path, id).map(Draft::Edge),
        };
        let Some(draft) = draft else { return };
        let text = draft.text();
        let Some(link) = text.get(span.clone()) else {
            return;
        };
        // The text area uses LF even when the JSON string contains CRLF.
        let start = span.start - text[..span.start].matches("\r\n").count();
        let end = start + link.len() - link.matches("\r\n").count();
        self.open_card_input(draft, w, cx);
        if let Some(input) = self
            .board
            .as_ref()
            .and_then(|v| v.edit.as_ref())
            .and_then(|e| e.input.as_ref())
        {
            input.update(cx, |field, cx| field.set_selected_range(start..end, cx));
        }
    }

    pub(super) fn start_canvas_replacement(
        &mut self,
        current: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let v = self.board.as_ref().ok_or("Canvas closed")?;
        if self.review.is_some() || self.move_progress.is_some() || !self.workspace.canvas {
            return Err("Workspace busy");
        }
        let patches = v.replacement_patches(current, cx)?;
        let last = current.and_then(|_| v.find.as_ref()?.last_replacement());
        let count = patches.iter().map(|p| p.spans.len()).sum();
        let draft = Draft::ReplaceMatches {
            current,
            path: v.path.clone(),
            rev: v.data.file_revision().to_owned(),
            patches,
            count,
        };
        self.open_card_input(draft, w, cx);
        if let Some(text) = last.filter(|text| !text.is_empty())
            && let Some(input) = self
                .board
                .as_ref()
                .and_then(|v| v.edit.as_ref())
                .and_then(|e| e.input.as_ref())
        {
            input.update(cx, |field, cx| {
                let end = text.len();
                field.set_value(text, w, cx);
                field.set_selected_range(0..end, cx);
            });
        }
        Ok(())
    }

    pub(super) fn open_mention_input(
        &mut self,
        draft: vault::board::CardDraft,
        text: String,
        range: std::ops::Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .board
            .as_ref()
            .is_some_and(|view| !view.read_only && view.edit.is_none())
        {
            self.status = "Карточка недоступна для редактирования".into();
            return;
        };
        self.open_card_input(Draft::Card(draft), w, cx);
        if let Some(input) = self
            .board
            .as_ref()
            .and_then(|v| v.edit.as_ref())
            .and_then(|e| e.input.as_ref())
        {
            input.update(cx, |field, cx| {
                field.set_value(text, w, cx);
                field.set_selected_range(range, cx);
            });
        }
    }

    fn open_card_input(&mut self, draft: Draft, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.board else { return };
        if view.read_only {
            return;
        }
        view.drag = None;
        view.gesture = None;
        view.wire = None;
        let input = cx
            .new(|cx| TextareaState::new(w, cx).default_value(draft.text().replace("\r\n", "\n")));
        input.update(cx, |i, cx| i.focus(w, cx));
        view.edit = Some(Edit {
            menu: None,
            layout: None,
            mode: if let Draft::Background(d) = &draft {
                d.mode().unwrap_or(BackgroundMode::Cover)
            } else {
                BackgroundMode::Cover
            },
            sample: None,
            fragment: match &draft {
                Draft::Target(d) if d.file() => Some(
                    cx.new(|cx| TextareaState::new(w, cx).default_value(d.subpath().to_owned())),
                ),
                _ => None,
            },
            _watch: if draft.creating() || matches!(&draft,Draft::Target(d) if d.file()) {
                Some(cx.observe(&input, |s, field, cx| {
                    if s.board
                        .as_ref()
                        .and_then(|v| v.edit.as_ref())
                        .and_then(|e| e.input.as_ref())
                        == Some(&field)
                    {
                        s.refresh_card_files(cx);
                    }
                }))
            } else {
                matches!(draft, Draft::Background(_) | Draft::Style(_))
                    .then(|| cx.observe(&input, |_, _, cx| cx.notify()))
            },
            ends: if let Draft::Style(d) = &draft {
                d.arrows()
            } else {
                None
            },
            kind: if let Draft::Target(d) = &draft {
                if d.file() {
                    NewCard::File
                } else {
                    NewCard::Link
                }
            } else if draft.wrapped_extra().is_some() {
                NewCard::Group
            } else {
                NewCard::Text
            },
            draft: Arc::new(draft),
            choices: Choices::default(),
            picked_fragment: None,
            input: Some(input),
            geometry: None,
            pending: false,
            plan: None,
            stage: Arc::new(()),
            submitted: None,
            replacement_page: 0,
            field_page: 0,
            placement_start: 0,
            placement_json: false,
            reviewed: false,
            error: None,
        });
        self.refresh_card_files(cx);
        cx.notify();
    }
    pub(super) fn drop_canvas_files(
        &mut self,
        paths: Vec<String>,
        p: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.board.as_ref() else {
            return;
        };
        if !view.accepts_file_cards()
            || self.rename.is_some()
            || self.deleting.is_some()
            || self.move_progress.is_some()
            || self.review.is_some()
            || !self.workspace.canvas
        {
            return;
        }
        let g = view.file_drop_geometry(p, self.workspace.canvas_options);
        match view.data.file_cards(&view.path, g, paths) {
            Ok(draft) => self.review_change(Draft::Object(draft), None, w, cx),
            Err(error) => {
                self.status = error;
                cx.notify()
            }
        }
    }
    pub(super) fn choose_wire_card(
        &mut self,
        draft: ObjectDraft,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.workspace.canvas
            || self.review.is_some()
            || self.move_progress.is_some()
            || self
                .board
                .as_ref()
                .is_none_or(|v| v.edit.is_some() || v.history.is_some() || v.external.is_some())
        {
            return;
        }
        self.open_card_input(Draft::Object(draft), w, cx);
        if let Some(edit) = self.board.as_mut().and_then(|v| v.edit.as_mut()) {
            edit.menu = Some(0);
            self.view_focus.focus(w, cx);
        }
    }
    pub(super) fn review_wire_removal(
        &mut self,
        draft: ObjectDraft,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.review_change(Draft::Object(draft), None, w, cx)
    }
    pub(super) fn cut_cards(&mut self, draft: CardDraft, w: &mut Window, cx: &mut Context<Self>) {
        self.review_change(Draft::Cut(draft), None, w, cx)
    }
    pub(super) fn paste_cards(
        &mut self,
        at: Option<Point<Pixels>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.board.as_ref() else {
            return;
        };
        if view.read_only {
            return;
        }
        let Some(text) = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        if text.len() > 8 * 1024 * 1024 {
            self.status = "Вставка больше 8 МиБ".into();
            return;
        }
        let pointer = at.unwrap_or_else(|| w.mouse_position());
        let local = pointer - view.bounds.get().origin;
        let pos = if view.bounds.get().contains(&pointer) && local.y >= px(48.) {
            local
        } else {
            middle(view)
        };
        self.paste_card_text(text, pos, w, cx);
    }

    fn paste_card_text(
        &mut self,
        text: String,
        pos: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.board.as_ref().filter(|v| !v.read_only) else {
            return;
        };
        let trimmed = text
            .trim_start()
            .trim_start_matches('\u{feff}')
            .trim_start();
        if trimmed.starts_with('{') && trimmed.contains(r#""nodes""#) {
            let world = view.center + (pos - middle(view) - view.pan) * (1. / view.scale());
            let opts = self.workspace.canvas_options;
            self.review_change(
                Draft::Paste {
                    path: view.path.clone(),
                    rev: view.data.file_revision().to_owned(),
                    clip: text,
                    x: opts.align(f32::from(world.x).round() as i32),
                    y: opts.align(f32::from(world.y).round() as i32),
                },
                None,
                w,
                cx,
            );
        } else if self.new_canvas_card(Some(pos), w, cx)
            && let Some(input) = self
                .board
                .as_ref()
                .and_then(|v| v.edit.as_ref())
                .and_then(|e| e.input.as_ref())
        {
            input.update(cx, |field, cx| field.set_value(text, w, cx));
        }
    }
    fn choose_card_image(&mut self, name: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(edit) = self
            .board
            .as_mut()
            .filter(|v| !v.read_only && v.external.is_none())
            .and_then(|v| v.edit.as_mut())
            .filter(|e| {
                matches!(e.draft.as_ref(), Draft::Background(_)) && !e.pending && e.plan.is_none()
            })
        else {
            return false;
        };
        let Some(input) = &edit.input else {
            return false;
        };
        if input.read(cx).is_composing()
            || (!name.is_empty()
                && !self
                    .v
                    .image_choices(&input.read(cx).value())
                    .contains(&name))
        {
            return false;
        }
        edit.error = None;
        input.update(cx, |v, cx| v.set_value(name.to_owned(), w, cx));
        cx.notify();
        true
    }

    fn new_canvas_card(
        &mut self,
        p: Option<Point<Pixels>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = &self.board else {
            return false;
        };
        if view.read_only
            || view.pending.is_some()
            || view.error.is_some()
            || view.edit.is_some()
            || view.history.is_some()
            || !self.workspace.canvas
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return false;
        }
        let g = view.file_drop_geometry(
            p.unwrap_or_else(|| middle(view)),
            self.workspace.canvas_options,
        );
        match view.data.new_card(&view.path, g) {
            Ok(new) => self.open_card_input(Draft::Object(new), w, cx),
            Err(error) => {
                self.status = error;
                cx.notify()
            }
        }
        true
    }
    fn delete_selection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.edit_selection(Tool::Remove, w, cx)
    }
    pub(super) fn edit_selection(&mut self, tool: Tool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.workspace.canvas || self.review.is_some() {
            return;
        }
        let Some(v) = &self.board else { return };
        if v.read_only || v.history.is_some() || v.edit.is_some() || v.pending.is_some() {
            return;
        }
        let Some((id, edge)) = v
            .selected_edge
            .and_then(|i| v.data.edges.get(i))
            .map(|e| (&e.id, true))
            .or_else(|| {
                v.selected_node
                    .and_then(|i| v.data.nodes.get(i))
                    .map(|n| (&n.id, false))
            })
        else {
            return;
        };
        if let Tool::InlineNote { update_links } = tool {
            if !edge
                && v.multi.is_empty()
                && v.external.is_none()
                && self.move_progress.is_none()
                && let Some(target) = v.data.target_draft(&v.path, id)
                && target.file()
                && target.value().to_ascii_lowercase().ends_with(".md")
            {
                self.review_change(Draft::InlineNote(target, update_links), None, w, cx);
            }
            return;
        }
        if let Tool::ExtractNote { update_links } = tool {
            if !edge
                && v.multi.is_empty()
                && v.external.is_none()
                && self.move_progress.is_none()
                && let Some(card) = v.data.card_draft(&v.path, id)
                && !card.is_group()
            {
                self.open_card_input(Draft::ExtractNote(card, update_links), w, cx);
            }
            return;
        }
        if matches!(tool, Tool::Reverse | Tool::AutoSides { .. }) {
            if edge && v.external.is_none() && v.viewport_ready() && self.move_progress.is_none() {
                let draft = match tool {
                    Tool::AutoSides { from, to } => v.data.automatic_sides(&v.path, id, from, to),
                    _ => v.data.reverse_connection(&v.path, id),
                };
                match draft {
                    Ok(connection) => self.review_connection(connection, w, cx),
                    Err(message) => {
                        self.status = message;
                        cx.notify();
                    }
                }
            }
            return;
        }
        if matches!(tool, Tool::Group) {
            if edge || v.external.is_some() || self.move_progress.is_some() {
                return;
            }
            match v.data.group_selection(&v.path, &v.selection()) {
                Ok(draft) => self.open_card_input(Draft::Object(draft), w, cx),
                Err(error) => {
                    self.status = error;
                    cx.notify()
                }
            }
            return;
        }
        if matches!(tool, Tool::Duplicate) && !edge {
            if let Some(draft) = v.data.selection_draft(&v.path, id, &v.multi) {
                let shift = self.workspace.canvas_options.spacing;
                let mut next = draft.moved(shift, shift);
                if next == draft.geometry() {
                    next = draft.moved(-shift, -shift)
                }
                self.review_geometry(draft, next, true, w, cx);
            }
            return;
        }
        if !v.multi.is_empty() {
            if matches!(tool, Tool::Style)
                && !edge
                && let Some(d) = v.data.style_selection(&v.path, &v.selection())
            {
                self.open_card_input(Draft::Style(d), w, cx)
            } else if matches!(tool, Tool::Remove)
                && let Some(d) = v.data.remove_selection(&v.path, &v.multi)
            {
                self.review_change(Draft::Object(d), None, w, cx);
            }
            return;
        }
        if matches!(tool, Tool::Background) && !edge {
            if let Some(d) = v.data.background_draft(&v.path, id) {
                match d.mode() {
                    Ok(_) => self.open_card_input(Draft::Background(d), w, cx),
                    Err(e) => {
                        self.status = e;
                        cx.notify()
                    }
                }
            }
        } else if matches!(tool, Tool::Style) {
            if let Some(d) = v.data.style_draft(&v.path, id, edge) {
                self.open_card_input(Draft::Style(d), w, cx)
            }
        } else if let Some(d) = v.data.remove_object(&v.path, id, edge) {
            self.review_change(Draft::Object(d), None, w, cx)
        }
    }
    pub(super) fn object_button(
        &self,
        v: &View,
        tool: Tool,
        compact: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let viewport = v.bounds.clone();
        let tint = self.selected();
        let lang = self.appearance.language;
        let (key, full, short) = match tool {
            Tool::Arrange if v.multi.is_empty() => (
                145142usize,
                lang.text("Слои и связи", "Layers and links"),
                lang.text("Порядок", "Arrange"),
            ),
            Tool::Arrange => (
                145142,
                lang.text("Выровнять и упорядочить", "Align and arrange"),
                lang.text("Порядок", "Arrange"),
            ),
            Tool::Group => (
                145141,
                lang.text("В группу", "Create group"),
                lang.text("Группа", "Group"),
            ),
            Tool::Duplicate => (
                145140,
                lang.text("Дублировать", "Duplicate"),
                lang.text("Копия", "Dup."),
            ),
            Tool::Note => (
                145110,
                lang.text("+ Заметка", "+ Note"),
                lang.text("+ Заметка", "+ Note"),
            ),
            Tool::Media => (
                145111,
                lang.text("+ Медиа", "+ Media"),
                lang.text("+ Медиа", "+ Media"),
            ),
            Tool::Background => (
                145090,
                lang.text("Фон", "Background"),
                lang.text("Фон", "Bg"),
            ),
            Tool::Style => (
                145066,
                lang.text("Оформление", "Style"),
                lang.text("Цвет", "Color"),
            ),
            Tool::Reverse => (
                145143,
                lang.text("Развернуть связь", "Reverse connection"),
                lang.text("Развернуть", "Reverse"),
            ),
            Tool::Remove => (
                145061,
                lang.text("Удалить", "Delete"),
                lang.text("Удал.", "Del"),
            ),
            _ => (145060, lang.text("+ Карточка", "+ Card"), "+ □"),
        };
        let label = if compact { short } else { full };
        let d = div()
            .id(key)
            .role(Role::Button)
            .aria_label(full)
            .flex_none()
            .whitespace_nowrap()
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .hover(move |d| d.bg(tint))
            .child(label)
            .on_click(cx.listener(move |s, _, w, cx| {
                if s.board
                    .as_ref()
                    .is_some_and(|active| std::rc::Rc::ptr_eq(&active.bounds, &viewport))
                {
                    if !matches!(tool, Tool::Arrange)
                        && let Some(v) = &mut s.board
                    {
                        v.arrange = None;
                    }
                    match tool {
                        Tool::Arrange => {
                            if let Some(v) = &mut s.board {
                                v.options_open = false;
                                if v.arrange.take().is_none() {
                                    v.arrange = Some(Default::default())
                                }
                                s.view_focus.focus(w, cx);
                                cx.notify();
                            }
                        }
                        Tool::New | Tool::Note | Tool::Media => {
                            if s.new_canvas_card(None, w, cx) && !matches!(tool, Tool::New) {
                                s.card_action(
                                    Action::Files(if matches!(tool, Tool::Note) {
                                        CardFiles::Notes
                                    } else {
                                        CardFiles::Media
                                    }),
                                    w,
                                    cx,
                                );
                            }
                        }
                        _ => s.edit_selection(tool, w, cx),
                    }
                }
            }));
        #[cfg(all(test, windows))]
        let d = if self
            .board
            .as_ref()
            .is_some_and(|a| std::rc::Rc::ptr_eq(&a.bounds, &v.bounds))
        {
            smoke::toolbar_point(d, key)
        } else {
            d
        };
        d
    }
    pub(super) fn review_geometry(
        &mut self,
        draft: CardDraft,
        next: Geometry,
        duplicate: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.review_change(
            if duplicate {
                Draft::Duplicate(draft)
            } else {
                Draft::Card(draft)
            },
            Some(next),
            w,
            cx,
        )
    }
    pub(super) fn review_connection(
        &mut self,
        c: vault::board::Connection,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.review_change(Draft::Connection(c), None, w, cx)
    }
    pub(super) fn review_arrangement(
        &mut self,
        title: &'static str,
        draft: vault::board::ArrangementDraft,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.review_change(Draft::Arrange(title, draft), None, w, cx)
    }
    pub(super) fn review_card_task(
        &mut self,
        id: &str,
        line: usize,
        checked: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.board.as_ref().filter(|v| !v.read_only && v.mcp_idle()) else {
            return;
        };
        let Some(index) = view.previews.get(id).map(|p| &p.tasks) else {
            return;
        };
        if !index.get(line).is_some_and(|r| r.done != checked) {
            return;
        }
        let Some(card) = view.data.card_draft(&view.path, id) else {
            return;
        };
        self.review_change(Draft::Task(card, index.clone(), line, checked), None, w, cx);
    }

    fn review_change(
        &mut self,
        draft: Draft,
        geometry: Option<Geometry>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = &mut self.board else { return };
        if view.read_only
            || view.edit.is_some()
            || !self.workspace.canvas
            || self.move_progress.is_some()
            || self.review.is_some()
        {
            return;
        }
        view.edit = Some(Edit {
            menu: None,
            layout: placements::Layout::new(&draft, self.workspace.canvas_options.spacing),
            draft: Arc::new(draft),
            kind: NewCard::Text,
            choices: Choices::default(),
            picked_fragment: None,
            geometry,
            mode: BackgroundMode::Cover,
            sample: None,
            _watch: None,
            ends: None,
            input: None,
            fragment: None,
            pending: false,
            plan: None,
            stage: Arc::new(()),
            submitted: None,
            replacement_page: 0,
            field_page: 0,
            placement_start: 0,
            placement_json: false,
            reviewed: false,
            error: None,
        });
        self.card_action(Action::Preview, w, cx)
    }
    pub(super) fn reload_cards(&mut self, path: &str, fit: bool, cx: &mut Context<Self>) {
        if let Some(v) = self.board.as_mut().filter(|v| v.path == path) {
            let mut next = View::loading(path.into(), &self.v, cx);
            next.read_only = v.read_only;
            next.view_group = v.view_group.clone();
            next.steps = std::mem::take(&mut v.steps);
            if !fit {
                next.zoom = v.zoom;
                next.pan = v.pan;
                next.retain_camera(v);
                next.resume = Some(v.suspend_view());
                next.take_card_state(v);
            }
            *v = next;
        }
        // Only the writer owns the new focus and any explicit fit request.
        // Sibling views stay interactive until their own projection is ready.
        self.notify_canvas_write(path, cx);
    }

    fn card_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.board else { return };
        let Some(edit) = &mut view.edit else { return };
        if edit.composing(cx) {
            return;
        }
        if matches!(action, Action::Review | Action::Save)
            && edit.plan.is_some()
            && edit.submitted != edit.values(cx)
        {
            edit.plan = None;
            edit.sample = None;
            edit.submitted = None;
            edit.stage = Arc::new(());
            edit.reviewed = false;
            edit.error = Some("Текст изменился. Проверьте правку заново.".into());
            if let Some(input) = &edit.input {
                input.update(cx, |i, cx| i.focus(w, cx));
            }
            cx.notify();
            return;
        }
        match action {
            Action::Mode(mode)
                if matches!(edit.draft.as_ref(), Draft::Background(_))
                    && !edit.pending
                    && edit.plan.is_none() =>
            {
                edit.mode = mode;
                edit.error = None;
            }
            Action::Tint(tint)
                if matches!(edit.draft.as_ref(), Draft::Style(_) | Draft::Background(_))
                    && !edit.pending
                    && edit.plan.is_none() =>
            {
                if let Some(input) = &edit.input {
                    input.update(cx, |v, cx| v.set_value(tint, w, cx));
                    edit.error = None;
                }
            }
            Action::Arrows(pair) if edit.ends.is_some() && !edit.pending && edit.plan.is_none() => {
                edit.ends = Some(pair);
                edit.error = None;
            }
            Action::Fragments(blocks)
                if edit.kind == NewCard::File && !edit.pending && edit.plan.is_none() =>
            {
                self.card_fragments(blocks, w, cx);
            }
            Action::Page(next)
                if edit.kind == NewCard::File && !edit.pending && edit.plan.is_none() =>
            {
                edit.choices.page(next);
            }
            Action::Kind(_) | Action::Files(_)
                if (edit.draft.creating()
                    || (matches!(action, Action::Files(_))
                        && matches!(edit.draft.as_ref(),Draft::Target(d) if d.file())))
                    && edit.draft.wrapped_extra().is_none()
                    && !edit.pending
                    && edit.plan.is_none() =>
            {
                let (kind, scope) = match action {
                    Action::Files(scope) => (NewCard::File, scope),
                    Action::Kind(kind) => (kind, CardFiles::All),
                    _ => unreachable!(),
                };
                if edit.menu.take().is_some() {
                    edit.stage = Arc::new(());
                }
                if kind == NewCard::File && edit.fragment.is_none() {
                    edit.fragment = Some(cx.new(|cx| TextareaState::new(w, cx)));
                }
                edit.kind = kind;
                if edit.choices.fragments.is_some() {
                    edit.choices = Choices::default();
                }
                edit.choices.scope = scope;
                edit.error = None;
                if let Some(input) = &edit.input {
                    input.update(cx, |v, cx| v.focus(w, cx));
                }
                self.refresh_card_files(cx);
            }
            Action::Cancel => {
                let return_to_find = matches!(edit.draft.as_ref(), Draft::ReplaceMatches { .. })
                    && view.find.is_some();
                view.edit = None;
                if return_to_find && view.mcp_idle() {
                    self.start_canvas_find(w, cx);
                } else {
                    self.view_focus.focus(w, cx);
                }
            }
            change @ (Action::ShiftFiles(_) | Action::ReflowFiles(_))
                if !edit.pending
                    && edit.plan.is_some()
                    && !view.read_only
                    && view.external.is_none()
                    && self.workspace.canvas =>
            {
                let Draft::Object(d) = edit.draft.as_ref() else {
                    return;
                };
                let next = match change {
                    Action::ShiftFiles(m) => d.shifted_files(m.dx, m.dy),
                    Action::ReflowFiles(columns) => d.reflow_files(columns),
                    _ => unreachable!(),
                };
                let Some(next) = next else { return };
                edit.draft = Arc::new(Draft::Object(next));
                edit.plan = None;
                edit.reviewed = false;
                self.card_action(Action::Preview, w, cx);
                return;
            }
            Action::Preview if !edit.pending && edit.plan.is_none() => {
                edit.replacement_page = 0;
                let draft = edit.draft.clone();
                edit.submitted = edit.values(cx);
                let (text, fragment) = edit.submitted.clone().unzip();
                let fragment = fragment.unwrap_or_default();
                let expected_revision = edit
                    .picked_fragment
                    .as_ref()
                    .filter(|(file, part, _)| {
                        text.as_ref() == Some(file) && part == fragment.as_str()
                    })
                    .map(|(_, _, revision)| revision.clone());
                let stale_fragment = self.appearance.language.text(
                    "Файл изменился. Откройте список фрагментов заново и повторите выбор.",
                    "Target changed. Reopen the fragment list and select again.",
                );
                let geometry = edit.geometry;
                let kind = edit.kind;
                let ends = edit.ends;
                let mode = edit.mode;
                let vault = self.v.clone();
                edit.stage = Arc::new(());
                let id = Arc::downgrade(&edit.stage);
                edit.reviewed = false;
                edit.pending = true;
                edit.error = None;
                self.view_focus.focus(w, cx);
                let active = id.clone();
                let task = cx.background_executor().spawn(async move {
                    if let (Draft::Background(d), Some(value)) = (draft.as_ref(), text.as_ref()) {
                        let (plan, bytes) = vault.plan_background(d, value, mode)?;
                        let sample = bytes
                            .map(|bytes| pictures::group_image(value, &bytes))
                            .transpose()?;
                        return Ok((plan, sample));
                    }
                    match (draft.as_ref(), geometry, text) {
                        (
                            Draft::Paste {
                                path,
                                rev,
                                clip,
                                x,
                                y,
                            },
                            _,
                            _,
                        ) => vault.plan_canvas_paste(path, rev, clip, *x, *y),
                        (Draft::Cut(d), _, _) => vault.plan_cut(d),
                        (Draft::Arrange(_, d), _, _) => vault.plan_arrangement(d),
                        (Draft::Style(d), _, Some(text)) => vault.plan_style(d, &text, ends),
                        (Draft::Object(d), _, _) if d.files() => vault.plan_file_cards(d),
                        (Draft::Object(d), _, _) if d.removing() => vault.plan_remove_object(d),
                        (Draft::Object(d), _, Some(text)) => {
                            vault.plan_new_card_with_fragment(d, kind, &text, &fragment)
                        }
                        (Draft::Target(d), _, Some(text)) => {
                            vault.plan_target(d, &text, d.file().then_some(fragment.as_ref()))
                        }
                        (Draft::Duplicate(c), Some(next), _) => vault.plan_duplicate(c, next),
                        (Draft::Card(c), Some(next), _) => vault.plan_card_geometry(c, next),
                        (
                            Draft::ReplaceMatches {
                                path, rev, patches, ..
                            },
                            _,
                            Some(text),
                        ) => vault.plan_canvas_replacements(path, rev, patches, &text),
                        (Draft::Task(c, tasks, line, checked), _, _) => {
                            vault.plan_card_task(c, tasks, *line, *checked)
                        }
                        (Draft::InlineNote(d, links), _, _) => vault.plan_inline_note(d, *links),
                        (Draft::ExtractNote(c, links), _, Some(file)) => {
                            vault.plan_card_note_with_links(c, &file, *links)
                        }
                        (Draft::Card(c), _, Some(text)) => vault.plan_card_text(c, &text),
                        (Draft::Connection(c), _, _) => vault.plan_connection(c),
                        (Draft::Edge(e), _, Some(text)) => vault.plan_edge_label(e, &text),
                        _ => Err("Нет правки".into()),
                    }
                    .and_then(|mut plan| {
                        plan.inspect_fragment(&vault, |bytes| {
                            crate::pdf::count_pages(bytes, || active.strong_count() == 0)
                        });
                        if expected_revision
                            .as_deref()
                            .is_some_and(|revision| plan.fragment_revision() != Some(revision))
                        {
                            return Err(stale_fragment.to_owned());
                        }
                        Ok((plan, None))
                    })
                });
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |s, cx| {
                        let Some(edit) = s.board.as_mut().and_then(|v| v.edit.as_mut()) else {
                            return;
                        };
                        if !id.ptr_eq(&Arc::downgrade(&edit.stage)) || !edit.pending {
                            return;
                        }
                        edit.pending = false;
                        edit.stage = Arc::new(());
                        if edit.composing(cx) || edit.submitted != edit.values(cx) {
                            edit.submitted = None;
                            edit.error = Some(
                                "Текст изменился во время проверки. Повторите проверку.".into(),
                            );
                            cx.notify();
                            return;
                        }
                        match result {
                            Ok((plan, sample)) => {
                                if let Some(layout) = &mut edit.layout {
                                    layout.refresh(&edit.draft, &plan);
                                }
                                edit.field_page = 0;
                                edit.plan = Some(plan);
                                edit.sample = sample.map(|(image, natural)| {
                                    cx.new(|cx| {
                                        cx.on_release(|s: &mut Sample, cx| {
                                            cx.drop_image(s.image.clone(), None)
                                        })
                                        .detach();
                                        Sample { image, natural }
                                    })
                                });
                            }
                            Err(e) => edit.error = Some(e),
                        }
                        cx.notify()
                    });
                })
                .detach();
            }
            Action::Back => {
                edit.replacement_page = 0;
                edit.stage = Arc::new(());
                edit.submitted = None;
                edit.sample = None;
                edit.plan = None;
                edit.reviewed = false;
                edit.error = None;
                if let Some(input) = &edit.input {
                    input.update(cx, |i, cx| i.focus(w, cx));
                }
            }
            Action::ReplacementPage(page)
                if edit
                    .replacement_review()
                    .is_some_and(|(pages, _)| page < pages) =>
            {
                edit.replacement_page = page;
            }
            Action::FieldPage(page)
                if edit.plan.as_ref().is_some_and(|p| page < p.field_pages()) =>
            {
                edit.field_page = page;
            }
            Action::PlacementPage(start)
                if edit
                    .plan
                    .as_ref()
                    .is_some_and(|p| start < p.file_placements().len()) =>
            {
                edit.placement_start = start;
            }
            Action::PlacementJson => edit.placement_json = !edit.placement_json,
            Action::Review if edit.plan.is_some() && view.external.is_none() => {
                edit.reviewed = !edit.reviewed
            }
            Action::Save => {
                let _ = self.save_reviewed_card(w, cx);
                return;
            }
            _ => return,
        }
        cx.notify()
    }
    fn save_reviewed_card(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let view = self
            .board
            .as_mut()
            .filter(|view| self.workspace.canvas && !view.read_only && view.external.is_none())
            .ok_or("Canvas unavailable or changed")?;
        let edit = view
            .edit
            .as_mut()
            .filter(|e| e.reviewed && !e.pending && !e.composing(cx) && e.submitted == e.values(cx))
            .ok_or("Review the current Canvas draft first")?;
        let plan = edit.plan.as_ref().ok_or("Missing Canvas preview")?;
        if let Some(clip) = plan.cut_fragment() {
            if let Err(reason) = self.v.check_canvas_cut(plan) {
                edit.reviewed = false;
                edit.error = Some(reason);
                cx.notify();
                return Err("Canvas or linked file changed. Clipboard untouched. Review again.");
            }
            cx.write_to_clipboard(ClipboardItem::new_string(clip.to_owned()));
            if cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref()
                != Some(clip)
            {
                edit.reviewed = false;
                edit.error = Some(
                    "Не удалось подтвердить точную копию в буфере обмена. Карточки не удалены."
                        .into(),
                );
                cx.notify();
                return Err("Canvas cut was not copied");
            }
        }
        if let Some(file) = plan.new_note_path()
            && {
                let key = file.to_lowercase();
                self.tabs
                    .iter()
                    .chain(self.linked_sources.values())
                    .any(|t| t.n.path.to_lowercase() == key)
            }
        {
            edit.reviewed = false;
            edit.error = Some("Путь новой заметки уже открыт в редакторе".into());
            cx.notify();
            return Err("The note path is already open in an editor");
        }
        let created = plan.new_note_path().map(str::to_owned);
        let result = if created.is_some() {
            Arc::make_mut(&mut self.v).apply_reviewed_card(plan, edit.reviewed)
        } else {
            self.v.apply_card_with_undo(plan, edit.reviewed)
        };
        match result {
            Err(e) => {
                edit.reviewed = false;
                edit.error = Some(e);
                cx.notify();
                return Err(if plan.new_note_path().is_some() {
                    "Conversion unconfirmed. Check draft.error, the note path and Canvas before retrying."
                } else {
                    "Canvas save unconfirmed. Refresh the Canvas before retrying."
                });
            }
            Ok(step) => {
                let selected = match edit.draft.as_ref() {
                    Draft::Arrange(_, _) if view.multi.is_empty() => view
                        .selected_node
                        .iter()
                        .map(|&i| view.data.nodes[i].id.clone())
                        .collect(),
                    Draft::Arrange(_, _) => view
                        .multi
                        .iter()
                        .map(|&i| view.data.nodes[i].id.clone())
                        .collect(),
                    Draft::Object(d) if d.wrapped_extra().is_some() => {
                        vec![d.id().to_owned()]
                    }
                    Draft::Card(c) | Draft::Duplicate(c) if edit.geometry.is_some() => {
                        let map = |id: &str| plan.duplicate_id(id).unwrap_or(id).to_owned();
                        if view
                            .data
                            .index
                            .get(c.id())
                            .is_some_and(|i| view.multi.contains(i))
                        {
                            view.multi
                                .iter()
                                .map(|&i| map(&view.data.nodes[i].id))
                                .collect()
                        } else {
                            vec![map(c.id())]
                        }
                    }
                    _ => Vec::new(),
                };
                let focus = plan.selection_targets().to_vec();
                if let Draft::ReplaceMatches {
                    current: Some(_),
                    patches,
                    ..
                } = edit.draft.as_ref()
                    && let Some(find) = view.find.as_mut()
                    && let Some(saved) = &step
                    && let Some((replacement, _)) = &edit.submitted
                {
                    find.after_replacement(saved, &patches[0], replacement);
                }
                view.steps.record(None, step);
                let path = view.path.clone();
                self.reload_cards(&path, false, cx);
                if let Some(view) = &mut self.board {
                    view.queue_selection(focus, selected);
                }
                self.view_focus.focus(w, cx);
                self.status = if let Some(note) = created {
                    format!("Холст сохранён · Создана заметка {note}")
                } else {
                    "Холст сохранён".into()
                };
            }
        }
        cx.notify();
        Ok(())
    }

    pub(crate) fn card_edit_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.group_jump_key(e, w, cx)
            || self.canvas_space_down(e, w, cx)
            || self.canvas_find_key(e, w, cx)
        {
            return true;
        }
        if let Some(index) = self
            .board
            .as_mut()
            .and_then(|v| v.edit.as_mut())
            .and_then(|e| e.menu.as_mut())
        {
            w.prevent_default();
            cx.stop_propagation();
            match e.keystroke.key.as_str() {
                "up" => *index = (*index + WIRE_ITEMS.len() - 1) % WIRE_ITEMS.len(),
                "down" => *index = (*index + 1) % WIRE_ITEMS.len(),
                "enter" if !e.is_held => {
                    let action = WIRE_ITEMS[*index].3;
                    self.card_action(action, w, cx);
                }
                "escape" if !e.is_held => self.card_action(Action::Cancel, w, cx),
                _ => {}
            }
            cx.notify();
            return true;
        }
        if let Some(edit) = self.board.as_ref().and_then(|v| v.edit.as_ref())
            && let Some(plan) = &edit.plan
            && plan.field_pages() > 1
            && !edit.composing(cx)
            && e.keystroke.modifiers == gpui::Modifiers::shift()
            && matches!(e.keystroke.key.as_str(), "pageup" | "pagedown")
        {
            let page = if e.keystroke.key == "pageup" {
                edit.field_page.saturating_sub(1)
            } else {
                (edit.field_page + 1).min(plan.field_pages() - 1)
            };
            w.prevent_default();
            cx.stop_propagation();
            self.card_action(Action::FieldPage(page), w, cx);
            return true;
        }
        if let Some(edit) = self.board.as_ref().and_then(|v| v.edit.as_ref())
            && let Some((pages, _)) = edit.replacement_review()
            && pages > 1
            && e.keystroke.modifiers == Default::default()
            && matches!(e.keystroke.key.as_str(), "pageup" | "pagedown")
        {
            let page = if e.keystroke.key == "pageup" {
                edit.replacement_page.saturating_sub(1)
            } else {
                (edit.replacement_page + 1).min(pages - 1)
            };
            w.prevent_default();
            cx.stop_propagation();
            self.card_action(Action::ReplacementPage(page), w, cx);
            return true;
        }
        if let Some(edit) = self.board.as_ref().and_then(|v| v.edit.as_ref())
            && let Some(plan) = &edit.plan
            && plan.file_placements().len() > placements::PAGE
            && !edit.composing(cx)
            && e.keystroke.modifiers == Default::default()
            && matches!(e.keystroke.key.as_str(), "pageup" | "pagedown")
        {
            let start = if e.keystroke.key == "pageup" {
                edit.placement_start.saturating_sub(placements::PAGE)
            } else {
                edit.placement_start + placements::PAGE
            };
            w.prevent_default();
            cx.stop_propagation();
            self.card_action(Action::PlacementPage(start), w, cx);
            return true;
        }
        if self.traversal_key(e, w, cx) || self.nudge_key(e, w, cx) {
            return true;
        }
        if self
            .board
            .as_ref()
            .is_some_and(|v| v.nudge_preview().is_some())
        {
            return false;
        }
        if self.arrangement_key(e, w, cx)
            || self.card_file_key(e, w, cx)
            || self.history_key(e, w, cx)
            || self.selection_key(e, w, cx)
        {
            return true;
        }
        if e.keystroke.key == "escape"
            && let Some(view) = &mut self.board
            && view.options_open
            && view.edit.is_none()
        {
            view.options_open = false;
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return true;
        }
        if e.keystroke.key == "enter"
            && self.view_focus.is_focused(w)
            && (e.keystroke.modifiers == gpui::Modifiers::default()
                || open::placement_chord(e.keystroke.modifiers))
            && let Some(view) = self.board.as_ref().filter(|v| {
                v.viewport_ready() && !v.options_open && v.external.is_none() && v.multi.is_empty()
            })
            && let Some(i) = view.selected_node
            && let Some(target) = view.card_destination(&view.data.nodes[i], &self.v)
            && (!open::placement_chord(e.keystroke.modifiers)
                || target.placement(e.keystroke.modifiers).is_some())
        {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                target.click(self, e.keystroke.modifiers, w, cx);
            }
            return true;
        }
        if e.keystroke.key == "delete"
            && self.view_focus.is_focused(w)
            && e.keystroke.modifiers == gpui::Modifiers::default()
            && self.board.as_ref().is_some_and(|v| {
                v.edit.is_none() && (v.selected_edge.is_some() || v.selected_node.is_some())
            })
        {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                self.delete_selection(w, cx)
            }
            return true;
        }
        if e.keystroke.key == "escape"
            && let Some(view) = &mut self.board
            && view.edit.is_none()
            && (view.marquee.is_some()
                || view.gesture.is_some()
                || view.wire.is_some()
                || view.selected_edge.is_some()
                || view.selected_node.is_some())
        {
            if view.marquee.take().is_none()
                && view.gesture.take().is_none()
                && view.wire.take().is_none()
            {
                view.set_nodes(Default::default());
            }
            view.drag = None;
            cx.stop_propagation();
            w.prevent_default();
            cx.notify();
            return true;
        }
        let Some(edit) = self.board.as_ref().and_then(|v| v.edit.as_ref()) else {
            return false;
        };
        if e.keystroke.key == "escape" && !edit.composing(cx) {
            cx.stop_propagation();
            w.prevent_default();
            if !e.is_held {
                self.card_action(Action::Cancel, w, cx)
            }
        }
        true
    }
    pub(crate) fn card_overlay(&self, cx: &Context<Self>) -> Option<Div> {
        let view = self.board.as_ref()?;
        if view.history.is_some() {
            return self.history_overlay(view, cx);
        }
        let edit = view.edit.as_ref()?;
        let lang = self.appearance.language;
        let id = Arc::downgrade(&edit.stage);
        let tint = self.selected();
        let button = |key: usize, label: &'static str, action: Action| {
            let id = id.clone();
            let d = div()
                .id(key)
                .role(Role::Button)
                .aria_label(label)
                .px_3()
                .py_2()
                .cursor_pointer()
                .rounded_md()
                .hover(move |d| d.bg(tint))
                .child(label)
                .on_click(cx.listener(move |s, _, w, cx| {
                    if s.board
                        .as_ref()
                        .and_then(|v| v.edit.as_ref())
                        .is_some_and(|e| id.ptr_eq(&Arc::downgrade(&e.stage)))
                    {
                        s.card_action(action, w, cx)
                    }
                }));
            #[cfg(all(test, windows))]
            let d = smoke::toolbar_point(d, key);
            d
        };
        if let Some(selected) = edit.menu {
            let mut list =
                div()
                    .flex()
                    .flex_col()
                    .p_3()
                    .gap_1()
                    .bg(self.panel())
                    .rounded_lg()
                    .shadow_lg()
                    .child(
                        div().px_3().py_2().font_weight(FontWeight::SEMIBOLD).child(
                            lang.text("Карточка на конце связи", "Card at end of connection"),
                        ),
                    );
            for (i, (_, ru, en, action)) in WIRE_ITEMS.into_iter().enumerate() {
                let label = lang.text(ru, en);
                list = list.child(
                    div()
                        .rounded_md()
                        .when(i == selected, |d| d.bg(tint))
                        .child(button(145130 + i, label, action)),
                );
            }
            return Some(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(rgba(0x00000055))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(list.id("canvas-wire-menu").max_h_full().overflow_y_scroll()),
            );
        }
        let mut area = div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(760.))
            .max_h_full()
            .rounded_lg()
            .shadow_lg()
            .border_1()
            .border_color(tint)
            .bg(self.panel())
            .p_4()
            .gap_2()
            .child(div().truncate().child(format!(
                "{} · {} {}",
                view.path,
                if matches!(edit.draft.as_ref(), Draft::Cut(_)) {
                    "Вырезать карточки"
                } else if matches!(edit.draft.as_ref(), Draft::Paste { .. }) {
                    "Вставка карточек"
                } else if matches!(
                    edit.draft.as_ref(),
                    Draft::ReplaceMatches {
                        current: Some(_),
                        ..
                    }
                ) {
                    lang.text("Заменить совпадение", "Replace match")
                } else if matches!(edit.draft.as_ref(), Draft::ReplaceMatches { .. }) {
                    lang.text("Заменить все совпадения", "Replace all matches")
                } else if let Draft::Task(_, _, _, checked) = edit.draft.as_ref() {
                    if *checked {
                        lang.text("Завершить задачу", "Complete task")
                    } else {
                        lang.text("Вернуть задачу в работу", "Reopen task")
                    }
                } else if let Draft::Arrange(title, _) = edit.draft.as_ref() {
                    *title
                } else if matches!(edit.draft.as_ref(), Draft::Duplicate(_)) {
                    lang.text("Дублирование карточек", "Duplicate cards")
                } else if let Draft::InlineNote(_, links) = edit.draft.as_ref() {
                    if *links {
                        lang.text(
                            "Текстовая копия с обновлением ссылок",
                            "Text copy with updated links",
                        )
                    } else {
                        lang.text("Текстовая копия заметки", "Text copy of note")
                    }
                } else if matches!(edit.draft.as_ref(), Draft::ExtractNote(..)) {
                    if matches!(edit.draft.as_ref(), Draft::ExtractNote(_, true)) {
                        lang.text(
                            "Преобразовать и обновить ссылки",
                            "Convert and update links",
                        )
                    } else {
                        lang.text("Преобразовать в заметку", "Convert to note")
                    }
                } else if let Draft::Target(d) = edit.draft.as_ref() {
                    if d.file() {
                        lang.text("Изменить файл карточки", "Change card file")
                    } else {
                        lang.text("Изменить веб-ссылку", "Edit web link")
                    }
                } else if matches!(edit.draft.as_ref(), Draft::Background(_)) {
                    lang.text("Фон группы", "Group background")
                } else if let Draft::Style(d) = edit.draft.as_ref() {
                    if d.count() > 1 {
                        lang.text("Цвет выделенных карточек ·", "Selected card color ·")
                    } else if edit.ends.is_some() {
                        lang.text("Оформление связи", "Connection style")
                    } else {
                        lang.text("Цвет карточки", "Card color")
                    }
                } else if let Draft::Object(d) = edit.draft.as_ref() {
                    if d.edge() {
                        lang.text("Удаление связи", "Delete connection")
                    } else if d.removing() {
                        lang.text("Удаление карточки", "Delete card")
                    } else if d.files() {
                        lang.text("Карточки из проводника", "Cards from file explorer")
                    } else if d.wrapped_extra().is_some() {
                        lang.text("Группа вокруг выделения", "Group selection")
                    } else if d.connected() {
                        lang.text("Новая карточка со связью", "New connected card")
                    } else {
                        lang.text("Новая карточка", "New card")
                    }
                } else if matches!(edit.draft.as_ref(),Draft::Connection(c) if c.reversing()) {
                    lang.text("Развернуть связь", "Reverse connection")
                } else if matches!(edit.draft.as_ref(), Draft::Connection(c) if c.resetting_sides())
                {
                    lang.text("Автоматическая привязка", "Automatic edge attachment")
                } else if matches!(edit.draft.as_ref(), Draft::Connection(_)) {
                    lang.text("Связь", "Connection")
                } else if edit.draft.is_edge() {
                    lang.text("Подпись связи", "Connection label")
                } else if edit.draft.is_group() {
                    lang.text("Группа", "Group")
                } else {
                    lang.text("Карточка", "Card")
                },
                match edit.draft.as_ref() {
                    Draft::ReplaceMatches {
                        current: Some(index),
                        ..
                    } => format!("№{}", index + 1),
                    Draft::ReplaceMatches { count, .. } => count.to_string(),
                    Draft::Style(d) if d.count() > 1 => d.count().to_string(),
                    _ => edit.draft.id().to_owned(),
                }
            )));
        let mut actions = div().flex().flex_wrap().gap_1().child(button(
            145020,
            lang.text("Отмена", "Cancel"),
            Action::Cancel,
        ));
        if let Draft::Card(card) = edit.draft.as_ref()
            && let Some((path, _, address)) = card.mention_target()
        {
            area = area.child(div().text_sm().text_color(self.accent()).child(format!(
                "{} · {} → {}",
                lang.text("Цель ссылки", "Link target"),
                address,
                path
            )));
        }
        if let Draft::ReplaceMatches {
            patches, current, ..
        } = edit.draft.as_ref()
        {
            if current.is_some() {
                let patch = &patches[0];
                let context = search::Excerpt::around(&patch.before, &patch.spans[0]);
                area = area.child(div().truncate().child(patch.id.clone())).child(
                    div().truncate().child(search::excerpt(
                        &context,
                        px(540.),
                        self.appearance.light,
                    )),
                );
            } else {
                area = area.child(format!(
                    "{} · {}",
                    lang.text("Объектов", "Objects"),
                    patches.len()
                ));
            }
            area = area.child(lang.text(
                "Введите замену одной строкой. Пустое поле удаляет совпадения.",
                "Enter a single line. Leave empty to delete matches.",
            ));
        }
        if let Some(message) = &view.external {
            area = area.child(div().text_color(self.accent()).child(message.clone()));
            if let Some(input) = edit.input.clone() {
                let fragment = edit.fragment.clone().filter(|_| edit.kind == NewCard::File);
                area = area.child(
                    div()
                        .id("copy-canvas-draft")
                        .cursor_pointer()
                        .child("Скопировать введённый текст")
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if !input.read(cx).is_composing()
                                && !fragment
                                    .as_ref()
                                    .is_some_and(|field| field.read(cx).is_composing())
                            {
                                let mut text = input.read(cx).value().to_string();
                                if let Some(field) = &fragment {
                                    text.push_str(&field.read(cx).value());
                                }
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                                s.status = "Текст правки холста скопирован".into();
                                cx.notify()
                            }
                        })),
                );
            }
        }
        if let Some(error) = &edit.error {
            area = area.child(div().text_color(self.accent()).child(error.clone()))
        }
        if edit.pending {
            area = area.child("Проверяем исходный JSON…")
        } else if let Some(plan) = &edit.plan {
            let total = plan.file_placements().len();
            let start = edit.placement_start;
            if plan.copied_definitions() > 0 {
                area = area.child(div().text_sm().child(format!(
                    "{} · {}",
                    lang.text(
                        "Определения из других частей заметки",
                        "Definitions from outside the excerpt"
                    ),
                    plan.copied_definitions()
                )));
            }
            if let Some((pages, _)) = edit.replacement_review()
                && pages > 1
            {
                let page = edit.replacement_page;
                area = area.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .child(format!("{} / {pages}", page + 1))
                        .when(page > 0, |row| {
                            row.child(button(
                                145200,
                                lang.text("Назад", "Previous"),
                                Action::ReplacementPage(page - 1),
                            ))
                        })
                        .when(page + 1 < pages, |row| {
                            row.child(button(
                                145201,
                                lang.text("Далее", "Next"),
                                Action::ReplacementPage(page + 1),
                            ))
                        }),
                );
            }
            if total > 0 {
                let end = (start + placements::PAGE).min(total);
                let label = if edit.placement_json {
                    lang.text("Карточки", "Cards")
                } else {
                    "JSON"
                };
                area = area.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(div().text_sm().child(format!(
                            "{} {}–{} / {}",
                            lang.text("Карточки", "Cards"),
                            start + 1,
                            end,
                            total
                        )))
                        .when(start > 0, |d| {
                            d.child(button(
                                145160,
                                lang.text("Назад", "Previous"),
                                Action::PlacementPage(start.saturating_sub(placements::PAGE)),
                            ))
                        })
                        .when(end < total, |d| {
                            d.child(button(
                                145161,
                                lang.text("Далее", "Next"),
                                Action::PlacementPage(end),
                            ))
                        })
                        .child(button(145162, label, Action::PlacementJson)),
                );
                if view.external.is_none() && !view.read_only {
                    if total > 1
                        && let Some((min, max, auto)) = plan.file_column_options()
                    {
                        let n = plan.file_columns();
                        let mut grid =
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1()
                                .child(format!(
                                    "{} {} × {}",
                                    lang.text("Сетка", "Grid"),
                                    n,
                                    total.div_ceil(n)
                                ));
                        for (id, label, count) in [
                            (145180, "−", n - 1),
                            (145181, "+", n + 1),
                            (145182, lang.text("В столбец", "Column"), 1),
                            (145183, lang.text("В ряд", "Row"), total),
                            (145184, lang.text("Авто", "Auto"), auto),
                        ] {
                            if count == n || !(min..=max).contains(&count) {
                                continue;
                            }
                            let hint = format!("{} · {count}", lang.text("Столбцов", "Columns"));
                            grid = grid.child(
                                button(id, label, Action::ReflowFiles(count))
                                    .aria_label(hint.clone())
                                    .tooltip(move |w, cx| {
                                        gpui_component::tooltip::Tooltip::new(hint.clone())
                                            .build(w, cx)
                                    }),
                            );
                        }
                        area = area.child(grid);
                    }
                    let mut controls = div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .items_center()
                        .child(lang.text("Сдвинуть все", "Move all"));
                    for (i, &m) in edit.placement_moves().iter().enumerate() {
                        let label = match m.key {
                            "left" => "←",
                            "up" => "↑",
                            "right" => "→",
                            "down" => "↓",
                            "clear" => lang.text("Найти свободное место", "Find free space"),
                            _ => lang.text("Вернуть на место", "Reset position"),
                        };
                        let hint = format!("{label} · Δx {} · Δy {}", m.dx, m.dy);
                        controls = controls.child(
                            button(145170 + i, label, Action::ShiftFiles(m))
                                .aria_label(hint.clone())
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                                }),
                        );
                    }
                    area = area.child(controls);
                }
                let (count, next) = placements::overlaps(plan, start);
                if count > 0 {
                    area = area.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1()
                            .child(self.tab_warning())
                            .child(format!(
                                "{} · {count}",
                                lang.text("Карточек с пересечениями", "Cards with overlaps")
                            ))
                            .when_some(next, |row, index| {
                                row.child(button(
                                    145163,
                                    lang.text(
                                        "К следующей странице с пересечениями",
                                        "Next page with overlaps",
                                    ),
                                    Action::PlacementPage(index),
                                ))
                            }),
                    );
                }
            }
            let mut source = div()
                .id(("card-review", edit.replacement_page + start * 2 + usize::from(edit.placement_json)))
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .p_3()
                .map(crate::fonts::code_style)
                .when(!matches!(edit.draft.as_ref(),Draft::ExtractNote(..)|Draft::ReplaceMatches{..}|Draft::Cut(_)|Draft::Paste{..}|Draft::Object(_)|Draft::Duplicate(_)|Draft::Arrange(_,_)),|d|d.child("Было"))
                .child(div().child(
                    if let (Draft::Card(c), Some(_)) = (edit.draft.as_ref(), edit.geometry) {
                        c.geometry().to_string()
                    } else if let Draft::Target(d) | Draft::InlineNote(d, _)=edit.draft.as_ref(){d.description()}else if let Draft::Background(d)=edit.draft.as_ref(){d.description()}else if let Draft::Style(d)=edit.draft.as_ref(){d.description()}else{
                        edit.draft.text().to_owned()
                    },
                ))
                .when_some(edit.draft.wrapped_extra().filter(|n|*n>0),|d,n|d.child(format!("При перемещении группы вместе с ней переместятся и невыделенные карточки внутри рамки · {n}")))
                .when_some(match edit.draft.as_ref(){Draft::Duplicate(c)=>Some(c.count()),_=>None},|d,n|d.child(format!("Карточек для копирования · {n}")))
                .child(if matches!(edit.draft.as_ref(), Draft::Cut(_)){"Содержимое групп попадёт в системный буфер обмена. Связи с оставшимися карточками удалятся. Файлы останутся на месте."} else if edit.draft.removing(){"Будут удалены перечисленные объекты со всеми их полями. Файлы останутся в хранилище."}
                else if matches!(edit.draft.as_ref(), Draft::ReplaceMatches { .. }) {
                    lang.text("Объекты · заменено / найдено. До и после в JSON", "Objects · replaced / found. Before and after in JSON")
                }
                else if matches!(edit.draft.as_ref(), Draft::ExtractNote(..)) {
                    lang.text("Сначала создаётся файл, затем меняется карточка. При конфликте файл останется в хранилище.", "The note is created first. A Canvas conflict leaves the note in the vault.")
                }
                else if matches!(edit.draft.as_ref(), Draft::InlineNote(..)) {
                    lang.text("Копируется сохранённая версия. Правки заметки больше не будут отображаться в карточке.", "Copy the saved version. Subsequent note edits will not appear on this card.")
                }
                else if matches!(edit.draft.as_ref(), Draft::Task(..)) {"Изменение флажка"}
                else if matches!(edit.draft.as_ref(),Draft::Style(_)|Draft::Background(_)|Draft::Target(_)){"Станет"}
                else if matches!(edit.draft.as_ref(),Draft::Object(d) if d.files()){lang.text("Будут добавлены ссылки на файлы. Сами файлы останутся на месте.", "Cards will link to the files at their current paths.")}
                else if matches!(edit.draft.as_ref(),Draft::Object(d) if d.connected()){"Будут добавлены карточка и связь"}
                else if edit.draft.wrapped_extra().is_some(){"Добавится рамка под карточками. Координаты карточек и связи сохранятся."}
                else if edit.draft.creating(){"Будет добавлена карточка"}
                else if matches!(edit.draft.as_ref(),Draft::Paste{..}){"Новые карточки и связи. Проверьте пути и ссылки внутри дополнительных полей, они сохраняются как есть."}
                else if matches!(edit.draft.as_ref(),Draft::Duplicate(_)) {"Новые карточки и внутренние связи. Ссылки внутри дополнительных полей остаются без изменений."}
                else if matches!(edit.draft.as_ref(),Draft::Arrange(_,d) if d.anchor_counts().is_some()) {
                    self.appearance.language.text("Стороны крепления до и после · карточки не переместятся", "Attachment sides before and after · cards stay in place")
                }
                else if matches!(edit.draft.as_ref(),Draft::Arrange(_,d) if d.changes_layers()) {"Слои до и после · координаты и связи сохранятся"}
                else if matches!(edit.draft.as_ref(),Draft::Arrange(_,d) if d.changes_size()) {"Размеры и координаты до и после"}
                else if matches!(edit.draft.as_ref(),Draft::Arrange(_,_)) {"Координаты до и после перемещения"}
                else if edit.geometry.is_some() {
                    "Новые координаты и размер"
                } else if matches!(edit.draft.as_ref(), Draft::Connection(_)) {
                    "Изменение связи"
                } else if edit.draft.is_edge() {
                    "Новая подпись связи в JSON"
                } else if edit.draft.is_group() {
                    "Новое название группы в JSON"
                } else {
                    "Новое значение text в JSON"
                })
                .when(plan.clipboard_reference_count() > 0, |s| {
                    let label = lang.text(
                        "Файлы карточек и фонов по ссылкам",
                        "Linked card files and backgrounds",
                    );
                    let hint = lang.text(
                        "В буфер входят только пути. Перед записью файлы будут проверены повторно.",
                        "The clipboard contains paths only. Files will be checked again before saving.",
                    );
                    s.child(div().rounded_md().p_2().bg(tint)
                        .child(format!("{label} · {}", plan.clipboard_reference_count()))
                        .child(div().child(hint)))
                })
                .when_some(plan.arrangement_impact(), |s, impact| {
                    let mut panel = div().rounded_md().p_2().bg(tint).flex().flex_col().gap_1();
                    let overlaps = lang.text("Новые пересечения", "New overlaps");
                    let fixed = lang.text("с неподвижными объектами", "with stationary objects");
                    panel = panel.child(div().when(impact.new_overlaps > 0, |d| d.text_color(self.accent()))
                        .child(format!("{overlaps} · {} ({fixed} · {})", impact.new_overlaps, impact.stationary_overlaps)));
                    for pair in &impact.overlap_examples {
                        panel = panel.child(format!("{:?} × {:?}", pair[0], pair[1]));
                    }
                    for (label, count, examples) in [
                        (lang.text("Вход в группу", "Entering group"), impact.entries, &impact.entry_examples),
                        (lang.text("Выход из группы", "Leaving group"), impact.exits, &impact.exit_examples),
                    ] {
                        if count > 0 {
                            panel = panel.child(format!("{label} · {count}"));
                            for pair in examples {
                                panel = panel.child(format!("{:?} · {:?}", pair[0], pair[1]));
                            }
                        }
                    }
                    s.child(panel)
                })
                .when_some(plan.fragment_review(),|s,review|{
                    let found=review["status"]=="found";
                    let label=if found{"Фрагмент найден"}else{"Проверьте ссылку перед сохранением"};
                    s.child(div().rounded_md().p_2().bg(tint).child(div().when(!found,|d|d.text_color(self.accent())).child(label))
                        .child(review["message"].as_str().unwrap_or_default().to_owned()))
                })
                .map(|s| if total == 0 {
                    s.child(div().child(edit.replacement_review().map_or_else(|| plan.token(), |(_, page)| page).to_owned()))
                } else {
                    s.when(!edit.placement_json, |s| {
                        if let Draft::Object(draft) = edit.draft.as_ref() {
                            s.child(self.placement_map(draft, plan, start))
                        } else { s }
                    }).child(self.placement_list(plan, start, edit.placement_json))
                })
                .when_some(edit.sample.as_ref(),|s,sample|{
                    let data=sample.read(cx);
                    let n=&view.data.nodes[view.data.index[edit.draft.id()]];
                    let k=(480.0/n.width as f32).min(150.0/n.height as f32);
                    let space=size(px(n.width as f32*k),px(n.height as f32*k));
                    let frame=div().relative().flex_none().w(space.width).h(space.height).overflow_hidden().bg(tint);
                    let mut budget=256;
                    s.child(paint_background(frame,data.image.clone(),edit.mode.key(),space,data.natural,k,&mut budget))
                })
                .child(format!(
                    "{} · {} {} · {} {} · {} {}",
                    lang.text("Дополнительные поля", "Extra fields"),
                    lang.text("сохранятся", "preserved"), plan.preserved_fields(),
                    lang.text("скопируются", "copied"), plan.copied_fields(),
                    lang.text("удалятся", "removed"), plan.removed_fields()
                ));
            if plan.removed_fields() > 0 {
                area = area.child(div().text_color(rgb(0xdf647b)).child(format!(
                    "{} · {}",
                    lang.text(
                        "Вместе с объектами удалятся дополнительные поля",
                        "Extra fields removed with objects"
                    ),
                    plan.removed_fields()
                )));
            }
            let pages = plan.field_pages();
            let page = edit.field_page;
            if pages > 1 {
                source = source.child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(format!(
                            "{} {} / {pages} · Shift+PgUp/PgDn",
                            lang.text("Поля", "Fields"),
                            page + 1
                        ))
                        .when(page > 0, |row| {
                            row.child(button(
                                145212,
                                lang.text("Назад", "Previous"),
                                Action::FieldPage(page - 1),
                            ))
                        })
                        .when(page + 1 < pages, |row| {
                            row.child(button(
                                145213,
                                lang.text("Далее", "Next"),
                                Action::FieldPage(page + 1),
                            ))
                        }),
                );
            }
            for (index, action, offset, text, more) in plan.field_page(page) {
                let prefix = if offset > 0 {
                    format!(
                        "#{} · {} · {offset} B …",
                        index + 1,
                        match action {
                            "removed" => lang.text("Удалится", "Removed"),
                            "copied" => lang.text("Скопируется", "Copied"),
                            _ => lang.text("Сохранится", "Preserved"),
                        }
                    )
                } else {
                    format!("#{} · ", index + 1)
                };
                let text = if offset == 0 && lang == vault::UiLanguage::En {
                    let label = match action {
                        "removed" => "Removed",
                        "copied" => "Copied",
                        _ => "Preserved",
                    };
                    text.split_once(" · ")
                        .map_or_else(|| text.to_owned(), |(_, body)| format!("{label} · {body}"))
                } else {
                    text.to_owned()
                };
                source = source.child(
                    div()
                        .when(action == "removed", |d| d.text_color(rgb(0xdf647b)))
                        .child(format!("{prefix}{text}{}", if more { "…" } else { "" })),
                )
            }
            area = area.h_full().child(source).child(button(
                145022,
                if edit.reviewed {
                    lang.text(
                        "☑ Изменения и поля проверены",
                        "☑ Changes and fields reviewed",
                    )
                } else {
                    lang.text(
                        "☐ Изменения и поля проверены",
                        "☐ Changes and fields reviewed",
                    )
                },
                Action::Review,
            ));
            if edit.input.is_some() {
                actions = actions.child(button(145023, "Назад", Action::Back));
            }
            if edit.reviewed && view.external.is_none() {
                actions = actions.child(button(
                    145024,
                    if matches!(edit.draft.as_ref(), Draft::Cut(_)) {
                        "Вырезать"
                    } else if edit.draft.removing() {
                        "Удалить"
                    } else {
                        lang.text("Сохранить", "Save")
                    },
                    Action::Save,
                ))
            }
        } else if let Some(input) = &edit.input {
            if let Draft::Style(d) = edit.draft.as_ref() {
                if d.mixed() {
                    area=area.child(lang.text("У карточек разные цвета. Выберите общий цвет или сбросьте все к цвету темы.", "These cards have different colors. Choose one color or reset all to the theme color."));
                }
                let value = input.read(cx).value();
                let current = value.trim();
                let mut palette = div().flex().flex_wrap().gap_1().items_center();
                for (i, key) in ["1", "2", "3", "4", "5", "6"].into_iter().enumerate() {
                    palette = palette.child(
                        button(145070 + i, key, Action::Tint(key))
                            .border_2()
                            .border_color(rgb(if current == key {
                                0x171719
                            } else {
                                color(Some(key), 0)
                            }))
                            .bg(rgb(color(Some(key), 0)))
                            .hover(move |d| {
                                d.border_color(rgb(0xffffff)).bg(rgb(color(Some(key), 0)))
                            })
                            .text_color(rgb(0x171719)),
                    )
                }
                palette = palette.child(button(
                    145076,
                    lang.text("Сбросить", "Reset"),
                    Action::Tint(""),
                ));
                if current.is_empty() {
                    palette = palette.child(lang.text("Цвет темы", "Theme color"));
                } else if current.starts_with('#')
                    && current.len() == 7
                    && current[1..].bytes().all(|b| b.is_ascii_hexdigit())
                {
                    palette = palette.child(
                        div()
                            .size(px(26.))
                            .rounded_md()
                            .border_1()
                            .border_color(self.accent())
                            .bg(rgb(color(Some(current), 0))),
                    );
                }
                area = area.child(palette);
                if let Some(ends) = edit.ends {
                    let mut arrows = div().flex().flex_wrap().gap_1();
                    for (i, (pair, label)) in [
                        ([false, false], lang.text("Без стрелок", "No arrows")),
                        ([true, false], lang.text("← Начало", "← Start")),
                        ([false, true], lang.text("Конец →", "End →")),
                        ([true, true], lang.text("↔ Обе", "↔ Both")),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        arrows = arrows.child(
                            div()
                                .rounded_md()
                                .when(pair == ends, |d| d.bg(tint))
                                .child(button(145080 + i, label, Action::Arrows(pair))),
                        )
                    }
                    area = area.child(arrows)
                }
                area = area.child(lang.text(
                    "Цвет от 1 до 6 или #RRGGBB. Пустое поле вернёт исходный цвет темы.",
                    "Enter 1 to 6 or #RRGGBB. Leave blank for the theme color.",
                ));
            }
            if matches!(edit.draft.as_ref(), Draft::Background(_)) {
                let mut modes = div().flex().flex_wrap().gap_1();
                for (i, (mode, name)) in [
                    (BackgroundMode::Cover, lang.text("Заполнить", "Cover")),
                    (BackgroundMode::Ratio, lang.text("Вписать", "Fit")),
                    (BackgroundMode::Repeat, lang.text("Повторять", "Repeat")),
                ]
                .into_iter()
                .enumerate()
                {
                    modes = modes.child(
                        div()
                            .rounded_md()
                            .when(edit.mode == mode, |d| d.bg(tint))
                            .child(button(145091 + i, name, Action::Mode(mode))),
                    )
                }
                area = area
                    .child(modes.child(button(145094, lang.text("Без фона", "Remove background"), Action::Tint(""))))
                    .child(lang.text("Путь к изображению от корня хранилища. Пустое поле удаляет фон.", "Image path relative to the vault root. Leave blank to remove the background."));
                for (i, path) in self
                    .v
                    .image_choices(&input.read(cx).value())
                    .into_iter()
                    .enumerate()
                {
                    let name = path.to_owned();
                    let id = id.clone();
                    let key = 145095usize + i;
                    let choice = div()
                        .id(key)
                        .role(Role::Button)
                        .aria_label(name.clone())
                        .cursor_pointer()
                        .truncate()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .hover(move |d| d.bg(tint))
                        .child(name.clone())
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.board
                                .as_ref()
                                .and_then(|v| v.edit.as_ref())
                                .is_some_and(|e| id.ptr_eq(&Arc::downgrade(&e.stage)))
                            {
                                s.choose_card_image(&name, w, cx);
                            }
                        }));
                    #[cfg(all(test, windows))]
                    let choice = smoke::toolbar_point(choice, key);
                    area = area.child(choice)
                }
            }
            if let Some(extra) = edit.draft.wrapped_extra() {
                area = area
                    .child(lang.text("Название группы (необязательно)", "Group name (optional)"));
                if extra > 0 {
                    area = area.child(format!(
                        "{} · {extra}",
                        lang.text(
                            "В рамку также попадут невыделенные карточки",
                            "Unselected cards also inside this group"
                        )
                    ));
                }
            } else if matches!(edit.draft.as_ref(), Draft::ExtractNote(..)) {
                area = area.child(if matches!(edit.draft.as_ref(), Draft::ExtractNote(_, true)) {
                    lang.text("Проверим ссылки в тексте. Свойства и неоднозначные адреса останутся без изменений.", "Check links in the body. Properties and ambiguous paths stay unchanged.")
                } else {
                    lang.text("Текст переносится без изменений. В другой папке проверьте относительные ссылки.", "Copy text as-is. Check relative links when changing folders.")
                });
                area = area.child(lang.text(
                    "Путь к новой заметке от корня хранилища, например Заметки/Идея.md. Папка должна существовать. Отмена на холсте сохранит файл.",
                    "New vault-relative note path, e.g. Notes/Idea.md. Use an existing folder. Canvas undo keeps the note.",
                ));
            } else if let Draft::Target(d) = edit.draft.as_ref() {
                area = area.child(if d.file() {
                    lang.text(
                        "Путь от корня хранилища · ↑ ↓ выбор · Enter подставить путь",
                        "Vault-relative path · ↑ ↓ to select · Enter to insert",
                    )
                } else {
                    lang.text(
                        "Адрес http:// или https://",
                        "URL starting with http:// or https://",
                    )
                });
            } else if edit.draft.creating() {
                let mut types = div().flex().flex_wrap().gap_1();
                for (id, kind, name) in [
                    (145062, NewCard::Text, lang.text("Текст", "Text")),
                    (145063, NewCard::Group, lang.text("Группа", "Group")),
                    (145064, NewCard::File, lang.text("Файл", "File")),
                    (145065, NewCard::Link, lang.text("Ссылка", "Link")),
                ] {
                    types = types.child(
                        div()
                            .rounded_md()
                            .when(edit.kind == kind, |d| d.bg(tint))
                            .child(button(id, name, Action::Kind(kind))),
                    )
                }
                area = area.child(types).child(match edit.kind {
                    NewCard::Text => lang.text("Текст в формате Markdown", "Markdown text"),
                    NewCard::Group => {
                        lang.text("Название группы (необязательно)", "Group name (optional)")
                    }
                    NewCard::File => lang.text(
                        "Поиск по имени или пути · ↑ ↓ выбор · Enter подставить путь",
                        "Search by name or path · ↑ ↓ to select · Enter to insert",
                    ),
                    NewCard::Link => lang.text(
                        "Адрес http:// или https://",
                        "URL starting with http:// or https://",
                    ),
                });
            }
            area = area.child(Textarea::new(input).h(px(
                if matches!(edit.draft.as_ref(), Draft::Style(_) | Draft::Background(_))
                    || edit.draft.is_group()
                    || edit.draft.is_edge()
                    || edit.kind != NewCard::Text
                {
                    64.
                } else {
                    240.
                },
            )));
            if edit.kind == NewCard::File {
                if let Some(fragment) = &edit.fragment {
                    area=area.child(lang.text("Фрагмент · #Заголовок, #^блок или #page=2 · пустое поле открывает файл целиком", "Fragment · #Heading, #^block or #page=2 · leave blank for the whole file"))
                        .child(Textarea::new(fragment).h(px(48.)));
                }
                let mut filters = div().flex().flex_wrap().gap_1();
                for (i, (scope, label)) in [
                    (CardFiles::All, lang.text("Все файлы", "All files")),
                    (CardFiles::Notes, lang.text("Заметки", "Notes")),
                    (CardFiles::Media, lang.text("Медиа и PDF", "Media and PDFs")),
                ]
                .into_iter()
                .enumerate()
                {
                    filters = filters.child(
                        div()
                            .rounded_md()
                            .when(
                                edit.choices.fragments.is_none() && edit.choices.scope == scope,
                                |d| d.bg(tint),
                            )
                            .child(button(145112 + i, label, Action::Files(scope))),
                    );
                }
                let path = input.read(cx).value();
                let base = self.v.is_base(&path);
                if base || path.to_ascii_lowercase().ends_with(".md") {
                    for (i, (blocks, label)) in [
                        (
                            false,
                            if base {
                                lang.text("Представления", "Views")
                            } else {
                                lang.text("Заголовки", "Headings")
                            },
                        ),
                        (true, lang.text("Блоки", "Blocks")),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if base && blocks {
                            continue;
                        }
                        filters = filters.child(
                            div()
                                .rounded_md()
                                .when(edit.choices.fragments == Some(blocks), |d| d.bg(tint))
                                .child(button(145120 + i, label, Action::Fragments(blocks))),
                        );
                    }
                }
                area = area.child(filters).child(self.card_file_choices(edit, cx));
                if edit.choices.rows.len() > files::PAGE {
                    area = area.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(edit.choices.offset > 0, |d| {
                                d.child(button(
                                    145115,
                                    lang.text("Назад", "Previous"),
                                    Action::Page(false),
                                ))
                            })
                            .child(format!(
                                "{}–{} из {}",
                                edit.choices.offset + 1,
                                (edit.choices.offset + files::PAGE).min(edit.choices.rows.len()),
                                edit.choices.rows.len()
                            ))
                            .when(
                                edit.choices.offset + files::PAGE < edit.choices.rows.len(),
                                |d| {
                                    d.child(button(
                                        145116,
                                        lang.text("Далее", "Next"),
                                        Action::Page(true),
                                    ))
                                },
                            ),
                    );
                }
            }
            actions = actions.child(button(
                145021,
                lang.text("Проверить", "Preview"),
                Action::Preview,
            ))
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000066))
                .p_4()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    area.child(actions)
                        .id("canvas-edit-scroll")
                        .overflow_y_scroll(),
                ),
        )
    }
}
