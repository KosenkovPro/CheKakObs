use super::*;
use vault::quick::CardFiles;

mod files;
mod menu;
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
    Remove,
}
const WIRE_ITEMS: [(&str, Action); 6] = [
    ("Текстовая карточка", Action::Kind(NewCard::Text)),
    ("Заметка из хранилища", Action::Files(CardFiles::Notes)),
    ("Медиа или PDF", Action::Files(CardFiles::Media)),
    ("Веб-ссылка", Action::Kind(NewCard::Link)),
    ("Группа", Action::Kind(NewCard::Group)),
    ("Отмена", Action::Cancel),
];
enum Draft {
    Target(vault::board::TargetDraft),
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
            Self::Paste { .. } | Self::Arrange(_, _) => "",
            Self::Target(d) => d.id(),
            Self::Background(d) => d.id(),
            Self::Style(d) => d.id(),
            Self::Object(d) => d.id(),
            Self::Task(c,..) | Self::Cut(c) | Self::Card(c) | Self::Duplicate(c) => c.id(),
            Self::Edge(e) => e.id(),
            Self::Connection(c) => c.id(),
        }
    }
    fn text(&self) -> &str {
        match self {
            Self::Target(d) => d.value(),
            Self::Background(d) => d.image(),
            Self::Style(d) => d.color(),
            Self::Cut(_)
            | Self::Paste { .. }
            | Self::Object(_)
            | Self::Duplicate(_)
            | Self::Arrange(_, _) => "",
            Self::Task(c, _, line, _) => c.text().lines().nth(line-1).unwrap_or(""),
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
            if self.label_bounds(index, curve).is_some_and(|r| r.contains(&p)) {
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
    input: Option<Entity<TextareaState>>,
    geometry: Option<Geometry>,
    pending: bool,
    plan: Option<CardPlan>,
    stage: Arc<()>,
    fragment: Option<Entity<TextareaState>>,
    submitted: Option<(SharedString, SharedString)>,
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
    pub(crate) fn guard_board_edit(&mut self, cx: &mut Context<Self>) -> bool {
        if self
            .board
            .as_ref()
            .is_some_and(|v| v.nudge_preview().is_some())
        {
            self.status = "Проверьте перемещение карточек или отмените его клавишей Esc".into();
            cx.notify();
            return false;
        }
        let Some(edit) = self.board.as_mut().and_then(|v| v.edit.as_mut()) else {
            return true;
        };
        edit.error.get_or_insert_with(|| {
            "Завершите или отмените правку холста, чтобы продолжить.".into()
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
                view.multi.clear();
                view.selected_node = view.data.index.get(&n.id).copied();
                view.selected_edge = None;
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
        let Some(view) = self.board.as_ref() else { return };
        if view.read_only || !view.mcp_idle() || !self.workspace.canvas
            || self.review.is_some() || self.move_progress.is_some() || view.edit.is_some()
        {
            return;
        }
        let Some((target, span)) = view.marked_source() else { return };
        let draft = match target {
            vault::CanvasMatch::Node(id) => view.data.card_draft(&view.path, id).map(Draft::Card),
            vault::CanvasMatch::Edge(id) => view.data.edge_draft(&view.path, id).map(Draft::Edge),
        };
        let Some(draft) = draft else { return };
        let text = draft.text();
        let Some(link) = text.get(span.clone()) else { return };
        // The text area uses LF even when the JSON string contains CRLF.
        let start = span.start - text[..span.start].matches("\r\n").count();
        let end = start + link.len() - link.matches("\r\n").count();
        self.open_card_input(draft, w, cx);
        if let Some(input) = self.board.as_ref().and_then(|v| v.edit.as_ref()).and_then(|e| e.input.as_ref()) {
            input.update(cx, |field, cx| field.set_selected_range(start..end, cx));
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
            input: Some(input),
            geometry: None,
            pending: false,
            plan: None,
            stage: Arc::new(()),
            submitted: None,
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
        let delta = p.unwrap_or_else(|| middle(view)) - middle(view) - view.pan;
        let world = view.center + delta * (1. / view.scale());
        let g = Geometry {
            x: self
                .workspace
                .canvas_options
                .align((f32::from(world.x) - 130.).round() as i32),
            y: self
                .workspace
                .canvas_options
                .align((f32::from(world.y) - 70.).round() as i32),
            width: 260,
            height: 140,
        };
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
        if matches!(tool, Tool::Reverse) {
            if edge && v.external.is_none() && v.viewport_ready() {
                match v.data.reverse_connection(&v.path, id) {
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
        let (key, label) = if matches!(tool, Tool::Arrange) {
            (
                145142usize,
                if v.multi.is_empty() {
                    "Слои"
                } else if compact {
                    "Порядок"
                } else {
                    "Выровнять и упорядочить"
                },
            )
        } else if matches!(tool, Tool::Group) {
            (
                145141usize,
                if compact {
                    "Группа"
                } else {
                    "В группу"
                },
            )
        } else if matches!(tool, Tool::Duplicate) {
            (
                145140usize,
                if compact {
                    "Копия"
                } else {
                    "Дублировать"
                },
            )
        } else if matches!(tool, Tool::Note) {
            (145110usize, "+ Заметка")
        } else if matches!(tool, Tool::Media) {
            (145111usize, "+ Медиа")
        } else if matches!(tool, Tool::Background) {
            (145090usize, "Фон")
        } else if matches!(tool, Tool::Style) {
            (
                145066usize,
                if compact {
                    "Цвет"
                } else {
                    "Оформление"
                },
            )
        } else if matches!(tool, Tool::Reverse) {
            (
                145143usize,
                if compact {
                    "Развернуть"
                } else {
                    "Развернуть связь"
                },
            )
        } else if matches!(tool, Tool::Remove) {
            (
                145061usize,
                if compact {
                    "Удал."
                } else {
                    "Удалить"
                },
            )
        } else {
            (
                145060usize,
                if compact {
                    "+ □"
                } else {
                    "+ Карточка"
                },
            )
        };
        let d = div()
            .id(key)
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
    pub(super) fn review_card_task(&mut self, id: &str, line: usize, checked: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.board.as_ref().filter(|v| !v.read_only && v.mcp_idle()) else {return};
        let Some(index) = view.previews.get(id).map(|p| &p.tasks) else { return };
        if !index.get(line).is_some_and(|r| r.done != checked) { return; }
        let Some(card) = view.data.card_draft(&view.path, id) else {return};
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
            draft: Arc::new(draft),
            kind: NewCard::Text,
            choices: Choices::default(),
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
            reviewed: false,
            error: None,
        });
        self.card_action(Action::Preview, w, cx)
    }
    pub(super) fn reload_cards(&mut self, path: &str, fit: bool, cx: &mut Context<Self>) {
        let steps = self
            .board
            .as_mut()
            .filter(|v| v.path == path)
            .map(|v| std::mem::take(&mut v.steps));
        let panes = self
            .split
            .iter_mut()
            .chain(self.grid.branches.iter_mut().map(|(_, p)| p))
            .filter_map(|p| match p.file.as_mut()? {
                pane_file::Preview::Board(v) => Some(v.as_mut()),
                _ => None,
            });
        for v in self
            .board
            .iter_mut()
            .chain(panes)
            .filter(|v| v.path == path)
        {
            let mut next = View::loading(path.into(), &self.v, cx);
            next.read_only = v.read_only;
            if !fit {
                next.zoom = v.zoom;
                next.pan = v.pan;
                next.retain_camera(v);
                next.card_folds = std::mem::take(&mut v.card_folds);
                next.card_scroll = std::mem::take(&mut v.card_scroll);
                next.figure_sources = std::mem::take(&mut v.figure_sources);
                next.unwrapped = std::mem::take(&mut v.unwrapped);
            }
            *v = next;
        }
        if let (Some(v), Some(steps)) = (&mut self.board, steps) {
            v.steps = steps;
        }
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
                view.edit = None;
                self.view_focus.focus(w, cx)
            }
            Action::Preview if !edit.pending && edit.plan.is_none() => {
                let draft = edit.draft.clone();
                edit.submitted = edit.values(cx);
                let (text, fragment) = edit.submitted.clone().unzip();
                let fragment = fragment.unwrap_or_default();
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
                        (Draft::Task(c, tasks, line, checked), _, _) => vault.plan_card_task(c, tasks, *line, *checked),
                        (Draft::Card(c), _, Some(text)) => vault.plan_card_text(c, &text),
                        (Draft::Connection(c), _, _) => vault.plan_connection(c),
                        (Draft::Edge(e), _, Some(text)) => vault.plan_edge_label(e, &text),
                        _ => Err("Нет правки".into()),
                    }
                    .map(|mut plan| {
                        plan.inspect_fragment(&vault, |bytes| {
                            crate::pdf::count_pages(bytes, || active.strong_count() == 0)
                        });
                        (plan, None)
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
            Action::Review if edit.plan.is_some() && view.external.is_none() => {
                edit.reviewed = !edit.reviewed
            }
            Action::Save
                if !view.read_only
                    && edit.reviewed
                    && self.workspace.canvas
                    && view.external.is_none() =>
            {
                let Some(plan) = &edit.plan else { return };
                if let Some(clip) = plan.cut_fragment() {
                    cx.write_to_clipboard(ClipboardItem::new_string(clip.to_owned()));
                    if cx
                        .read_from_clipboard()
                        .and_then(|item| item.text())
                        .as_deref()
                        != Some(clip)
                    {
                        edit.reviewed = false;
                        edit.error=Some("Не удалось подтвердить точную копию в буфере обмена. Карточки не удалены.".into());
                        cx.notify();
                        return;
                    }
                }
                match self.v.apply_card_with_undo(plan, edit.reviewed) {
                    Err(e) => {
                        edit.reviewed = false;
                        edit.error = Some(e)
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
                        view.steps.record(None, step);
                        let path = view.path.clone();
                        self.reload_cards(&path, false, cx);
                        if let Some(view) = &mut self.board {
                            view.queue_selection(focus, selected);
                        }
                        self.view_focus.focus(w, cx);
                        self.status = "Холст сохранён".into();
                    }
                }
            }
            _ => return,
        }
        cx.notify()
    }
    pub(crate) fn card_edit_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.canvas_find_key(e, w, cx) {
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
                    let action = WIRE_ITEMS[*index].1;
                    self.card_action(action, w, cx);
                }
                "escape" if !e.is_held => self.card_action(Action::Cancel, w, cx),
                _ => {}
            }
            cx.notify();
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
                || open::window_chord(e.keystroke.modifiers))
            && let Some(view) = self.board.as_ref().filter(|v| {
                v.viewport_ready() && !v.options_open && v.external.is_none() && v.multi.is_empty()
            })
            && let Some(i) = view.selected_node
            && let Some(target) = view.card_destination(&view.data.nodes[i], &self.v)
            && (!open::window_chord(e.keystroke.modifiers) || target.modes().contains(&"window"))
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
        let id = Arc::downgrade(&edit.stage);
        let tint = self.selected();
        let button = |key: usize, label: &'static str, action: Action| {
            let id = id.clone();
            let d = div()
                .id(key)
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
            let mut list = div()
                .flex()
                .flex_col()
                .p_3()
                .gap_1()
                .bg(self.panel())
                .rounded_lg()
                .shadow_lg()
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Карточка на конце связи"),
                );
            for (i, (label, action)) in WIRE_ITEMS.into_iter().enumerate() {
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
                } else if let Draft::Task(_,_,_,checked) = edit.draft.as_ref() {
                    if *checked {"Завершить задачу"} else {"Вернуть задачу в работу"}
                } else if let Draft::Arrange(title, _) = edit.draft.as_ref() {
                    *title
                } else if matches!(edit.draft.as_ref(), Draft::Duplicate(_)) {
                    "Дублирование карточек"
                } else if let Draft::Target(d) = edit.draft.as_ref() {
                    if d.file() {
                        "Изменить файл карточки"
                    } else {
                        "Изменить веб-ссылку"
                    }
                } else if matches!(edit.draft.as_ref(), Draft::Background(_)) {
                    "Фон группы"
                } else if let Draft::Style(d) = edit.draft.as_ref() {
                    if d.count() > 1 {
                        "Цвет выделенных карточек ·"
                    } else if edit.ends.is_some() {
                        "Оформление связи"
                    } else {
                        "Цвет карточки"
                    }
                } else if let Draft::Object(d) = edit.draft.as_ref() {
                    if d.edge() {
                        "Удаление связи"
                    } else if d.removing() {
                        "Удаление карточки"
                    } else if d.files() {
                        "Карточки из проводника"
                    } else if d.wrapped_extra().is_some() {
                        "Группа вокруг выделения"
                    } else if d.connected() {
                        "Новая карточка со связью"
                    } else {
                        "Новая карточка"
                    }
                } else if matches!(edit.draft.as_ref(),Draft::Connection(c) if c.reversing()) {
                    "Развернуть связь"
                } else if matches!(edit.draft.as_ref(), Draft::Connection(_)) {
                    "Связь"
                } else if edit.draft.is_edge() {
                    "Подпись связи"
                } else if edit.draft.is_group() {
                    "Группа"
                } else {
                    "Карточка"
                },
                match edit.draft.as_ref() {
                    Draft::Style(d) if d.count() > 1 => d.count().to_string(),
                    _ => edit.draft.id().to_owned(),
                }
            )));
        let mut actions =
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .child(button(145020, "Отмена", Action::Cancel));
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
            let mut source = div()
                .id("card-review")
                .flex_1()
                .min_h_0()
                .overflow_scroll()
                .p_3()
                .font_family(crate::fonts::mono())
                .when(!matches!(edit.draft.as_ref(),Draft::Cut(_)|Draft::Paste{..}|Draft::Object(_)|Draft::Duplicate(_)|Draft::Arrange(_,_)),|d|d.child("Было"))
                .child(div().child(
                    if let (Draft::Card(c), Some(_)) = (edit.draft.as_ref(), edit.geometry) {
                        c.geometry().to_string()
                    } else if let Draft::Target(d)=edit.draft.as_ref(){d.description()}else if let Draft::Background(d)=edit.draft.as_ref(){d.description()}else if let Draft::Style(d)=edit.draft.as_ref(){d.description()}else{
                        edit.draft.text().to_owned()
                    },
                ))
                .when_some(edit.draft.wrapped_extra().filter(|n|*n>0),|d,n|d.child(format!("При перемещении группы вместе с ней переместятся и невыделенные карточки внутри рамки · {n}")))
                .when_some(match edit.draft.as_ref(){Draft::Duplicate(c)=>Some(c.count()),_=>None},|d,n|d.child(format!("Карточек для копирования · {n}")))
                .child(if matches!(edit.draft.as_ref(), Draft::Cut(_)){"Содержимое групп попадёт в системный буфер обмена. Связи с оставшимися карточками удалятся. Файлы останутся на месте."} else if edit.draft.removing(){"Будут удалены перечисленные объекты со всеми их полями. Файлы останутся в хранилище."}
                else if matches!(edit.draft.as_ref(), Draft::Task(..)) {"Изменение флажка"}
                else if matches!(edit.draft.as_ref(),Draft::Style(_)|Draft::Background(_)|Draft::Target(_)){"Станет"}
                else if matches!(edit.draft.as_ref(),Draft::Object(d) if d.files()){"Будут добавлены ссылки на файлы. Сами файлы останутся на месте."}
                else if matches!(edit.draft.as_ref(),Draft::Object(d) if d.connected()){"Будут добавлены карточка и связь"}
                else if edit.draft.wrapped_extra().is_some(){"Добавится рамка под карточками. Координаты карточек и связи сохранятся."}
                else if edit.draft.creating(){"Будет добавлена карточка"}
                else if matches!(edit.draft.as_ref(),Draft::Paste{..}){"Новые карточки и связи. Проверьте пути и ссылки внутри дополнительных полей, они сохраняются как есть."}
                else if matches!(edit.draft.as_ref(),Draft::Duplicate(_)) {"Новые карточки и внутренние связи. Ссылки внутри дополнительных полей остаются без изменений."}
                else if matches!(edit.draft.as_ref(),Draft::Arrange(_,d) if d.changes_layers()) {"Слои до и после · координаты и связи сохранятся"}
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
                .when_some(plan.fragment_review(),|s,review|{
                    let found=review["status"]=="found";
                    let label=if found{"Фрагмент найден"}else{"Проверьте ссылку перед сохранением"};
                    s.child(div().rounded_md().p_2().bg(tint).child(div().when(!found,|d|d.text_color(self.accent())).child(label))
                        .child(review["message"].as_str().unwrap_or_default().to_owned()))
                })
                .child(div().child(plan.token().to_owned()))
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
                    "Дополнительные поля · сохранятся {} · удалятся {}",
                    plan.fields().len()-plan.removed_fields(),plan.removed_fields()
                ));
            if plan.removed_fields() > 0 {
                area = area.child(div().text_color(rgb(0xdf647b)).child(format!(
                    "Вместе с объектами удалятся дополнительные поля · {}",
                    plan.removed_fields()
                )));
            }
            for field in plan.fields() {
                source = source.child(div().child(field.clone()))
            }
            area = area.h_full().child(source).child(button(
                145022,
                if edit.reviewed {
                    "☑ Изменения и поля проверены"
                } else {
                    "☐ Изменения и поля проверены"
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
                        "Сохранить"
                    },
                    Action::Save,
                ))
            }
        } else if let Some(input) = &edit.input {
            if let Draft::Style(d) = edit.draft.as_ref() {
                if d.mixed() {
                    area=area.child("У карточек разные цвета. Выберите общий цвет или сбросьте все к цвету темы.");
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
                palette = palette.child(button(145076, "Сбросить", Action::Tint("")));
                if current.is_empty() {
                    palette = palette.child("Цвет темы");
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
                        ([false, false], "Без стрелок"),
                        ([true, false], "← Начало"),
                        ([false, true], "Конец →"),
                        ([true, true], "↔ Обе"),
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
                area = area
                    .child("Цвет от 1 до 6 или #RRGGBB. Пустое поле вернёт исходный цвет темы.");
            }
            if matches!(edit.draft.as_ref(), Draft::Background(_)) {
                let mut modes = div().flex().flex_wrap().gap_1();
                for (i, (mode, name)) in [
                    (BackgroundMode::Cover, "Заполнить"),
                    (BackgroundMode::Ratio, "Вписать"),
                    (BackgroundMode::Repeat, "Повторять"),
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
                    .child(modes.child(button(145094, "Без фона", Action::Tint(""))))
                    .child("Путь к изображению от корня хранилища. Пустое поле удаляет фон.");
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
                        .cursor_pointer()
                        .truncate()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .hover(move |d| d.bg(tint))
                        .child(name.clone())
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if let Some(edit) = s.board.as_mut().and_then(|v| v.edit.as_mut())
                                && id.ptr_eq(&Arc::downgrade(&edit.stage))
                                && !edit.pending
                                && edit.plan.is_none()
                                && let Some(input) = &edit.input
                                && !input.read(cx).is_composing()
                            {
                                edit.error = None;
                                input.update(cx, |v, cx| v.set_value(name.clone(), w, cx))
                            }
                        }));
                    #[cfg(all(test, windows))]
                    let choice = smoke::toolbar_point(choice, key);
                    area = area.child(choice)
                }
            }
            if let Some(extra) = edit.draft.wrapped_extra() {
                area = area.child("Название группы (необязательно)");
                if extra > 0 {
                    area = area.child(format!(
                        "В рамку также попадут невыделенные карточки · {extra}"
                    ));
                }
            } else if let Draft::Target(d) = edit.draft.as_ref() {
                area = area.child(if d.file() {
                    "Путь от корня хранилища · ↑ ↓ выбор · Enter подставить путь"
                } else {
                    "Адрес http:// или https://"
                });
            } else if edit.draft.creating() {
                let mut types = div().flex().flex_wrap().gap_1();
                for (id, kind, name) in [
                    (145062, NewCard::Text, "Текст"),
                    (145063, NewCard::Group, "Группа"),
                    (145064, NewCard::File, "Файл"),
                    (145065, NewCard::Link, "Ссылка"),
                ] {
                    types = types.child(
                        div()
                            .rounded_md()
                            .when(edit.kind == kind, |d| d.bg(tint))
                            .child(button(id, name, Action::Kind(kind))),
                    )
                }
                area = area.child(types).child(match edit.kind {
                    NewCard::Text => "Текст в формате Markdown",
                    NewCard::Group => "Название группы (необязательно)",
                    NewCard::File => "Поиск по имени или пути · ↑ ↓ выбор · Enter подставить путь",
                    NewCard::Link => "Адрес http:// или https://",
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
                    area=area.child("Фрагмент · #Заголовок, #^блок или #page=2 · пустое поле открывает файл целиком")
                        .child(Textarea::new(fragment).h(px(48.)));
                }
                let mut filters = div().flex().flex_wrap().gap_1();
                for (i, (scope, label)) in [
                    (CardFiles::All, "Все файлы"),
                    (CardFiles::Notes, "Заметки"),
                    (CardFiles::Media, "Медиа и PDF"),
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
                                "Представления"
                            } else {
                                "Заголовки"
                            },
                        ),
                        (true, "Блоки"),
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
                                d.child(button(145115, "Назад", Action::Page(false)))
                            })
                            .child(format!(
                                "{}–{} из {}",
                                edit.choices.offset + 1,
                                (edit.choices.offset + files::PAGE).min(edit.choices.rows.len()),
                                edit.choices.rows.len()
                            ))
                            .when(
                                edit.choices.offset + files::PAGE < edit.choices.rows.len(),
                                |d| d.child(button(145116, "Далее", Action::Page(true))),
                            ),
                    );
                }
            }
            actions = actions.child(button(145021, "Проверить", Action::Preview))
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
