use super::*;
use crate::search_navigation::WindowHit;
use palette::Target;
mod agent;
mod layout;

const DEFAULT_WIDTH: u16 = 310;

impl Popout {
    pub(super) fn left_key(&self) -> Option<&'static str> {
        if self.files.visible {
            Some("files")
        } else if self.marks {
            Some("bookmarks")
        } else {
            self.search.visible.then_some("search")
        }
    }

    fn preferred_left(&self, keys: &[&'static str]) -> Option<&'static str> {
        self.left_key()
            .or(self.last_left)
            .filter(|k| keys.contains(k))
            .or_else(|| keys.first().copied())
    }

    fn set_left_panel(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.search.input.read(cx).is_composing() {
            return;
        }
        match key {
            "files" => self.show_files(w, cx),
            "hide" if self.files.visible => self.hide_files(w, cx),
            "search" => self.open_search(w, cx),
            "bookmarks" if !self.marks => self.toggle_marks(w, cx),
            "hide" if self.marks => self.toggle_marks(w, cx),
            "hide" => self.hide_search(w, cx),
            _ => {}
        }
    }

    pub(super) fn left_command(&mut self, cmd: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        let current = self.left_key();
        let Ok(keys) = self.desk.read_with(cx, |d, _| d.window_left_keys()) else {
            return;
        };
        let next = match cmd {
            Cmd::ToggleLeft if current.is_some() => Some("hide"),
            Cmd::ToggleLeft => self.preferred_left(&keys),
            Cmd::CycleLeft(_) if current.is_none() && self.last_left.is_some() => {
                self.preferred_left(&keys)
            }
            Cmd::CycleLeft(forward) => panel_order::adjacent(&keys, current.unwrap_or(""), forward),
            _ => None,
        };
        if let Some(key) = next {
            self.set_left_panel(key, w, cx);
        }
    }

    fn left_width(&self) -> u16 {
        self.search
            .width
            .unwrap_or(if self.marks { 272 } else { 288 })
    }
    pub(super) fn panel_widths(&self, d: &Desk, w: &Window) -> [Pixels; 2] {
        let left = self.left_key().is_some();
        let right = d
            .window_mentions
            .get(&w.window_handle().window_id())
            .filter(|r| r.visible && d.rail_enabled(r.kind));
        if let Some(rail) = right.filter(|r| left && r.is_docked(d)) {
            let strip = if rail.has_tabs(d, false) { 40. } else { 0. };
            let viewport = f32::from(w.viewport_size().width);
            let room = (viewport - 380. - strip)
                .max(160.)
                .min((viewport * 0.70 - strip).max(0.));
            return [px(f32::from(self.left_width()).min(room)), px(strip)];
        }
        let requested = [
            if left {
                f32::from(self.left_width())
            } else {
                0.
            },
            right.map_or(0., |r| f32::from(r.width)),
        ];
        let viewport = f32::from(w.viewport_size().width);
        let count = usize::from(left) + usize::from(right.is_some());
        // When narrow keep a usable portion of the editor. Only the rendered
        // widths shrink. The per-window preferences survive the resize.
        let room = (viewport - 380.)
            .max(160. * count as f32)
            .min(viewport * 0.70);
        let half = room / 2.;
        std::array::from_fn(|i| px(requested[i].min(half + (half - requested[1 - i]).max(0.))))
    }
    pub(super) fn left_panel(
        &self,
        d: &Desk,
        header: Option<Div>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let h = w.window_handle();
        let body = if self.files.visible {
            self.files_view(d, h, cx)
        } else if self.marks {
            div()
                .flex()
                .flex_col()
                .min_h_0()
                .flex_1()
                .child(self.marks_view(d, h, cx))
        } else {
            self.search_view(d, cx)?
        };
        let id = self.search.input.entity_id();
        let accent = d.accent();
        let swapped = d.sidebars_swapped();
        let divider = div()
            .id(("window-left-divider", id))
            .absolute()
            .when(swapped, |bar| bar.left_0())
            .when(!swapped, |bar| bar.right_0())
            .top_0()
            .h_full()
            .w(px(5.))
            .cursor(CursorStyle::ResizeColumn)
            .hover(move |d| d.bg(accent))
            .tooltip(|w, cx| {
                gpui_component::tooltip::Tooltip::new("Изменить ширину · Двойной щелчок для сброса")
                    .build(w, cx)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|p, e: &MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        p.search.width = None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .on_drag(Divider(id), |drag, _, _, cx| cx.new(|_| *drag))
            .on_drag_move::<Divider>(cx.listener(move |p, e: &DragMoveEvent<Divider>, w, cx| {
                if w.window_handle() == h && e.drag(cx).0 == id {
                    let x = e.event.position.x;
                    let width = if swapped {
                        w.viewport_size().width - x
                    } else {
                        x
                    };
                    p.search.width =
                        Some((f32::from(width) + 2.5).round().clamp(160., 600.) as u16);
                    cx.notify();
                }
            }));
        Some(
            div()
                .relative()
                .flex()
                .flex_none()
                .min_h_0()
                .overflow_hidden()
                .w(self.panel_widths(d, w)[0])
                .flex_col()
                .children(header)
                .child(body.flex_1().min_h_0().w_full())
                .child(divider),
        )
    }
}

#[derive(Clone, Copy)]
struct Divider(EntityId);
impl Render for Divider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.)).cursor(CursorStyle::ResizeColumn)
    }
}

pub(crate) struct Rail {
    pub(crate) docked: std::collections::BTreeSet<String>,
    pub(crate) navigation_percent: u8,
    preferred_companion: Option<RightTab>,
    pub(crate) companion: Option<RightTab>,
    window: AnyWindowHandle,
    width: u16,
    pub(crate) tags: Option<vault::WindowTags>,
    pins: std::collections::BTreeMap<RightTab, EntityId>,
    pub(crate) visible: bool,
    pub(crate) kind: RightTab,
    pub(super) index: references::Indices,
    pub(crate) panel: backlinks::Panel,
    pub(crate) plain: backlinks::Panel,
    pub(crate) catalog: crate::properties::CatalogPanel,
    pub(super) history: Option<history::WindowHistory>,
    pub(crate) suggestions: Option<suggestions::Panel>,
    jump: Arc<()>,
    pub(crate) error: Option<String>,
}

impl Rail {
    fn is_docked(&self, d: &Desk) -> bool {
        self.visible
            && d.rail_enabled(self.kind)
            && d.right_tabs()
                .iter()
                .any(|(key, (kind, _, _))| *kind == self.kind && self.docked.contains(*key))
    }

    fn has_tabs(&self, d: &Desk, docked: bool) -> bool {
        d.right_tabs().iter().any(|(key, (kind, _, _))| {
            d.rail_enabled(*kind) && self.docked.contains(*key) == docked
        })
    }

    fn header(&self, d: &Desk, docked: Option<bool>, vertical: bool, cx: &Context<Desk>) -> Div {
        let h = self.window;
        let id = self.id();
        d.right_header(
            if docked == Some(true) {
                self.companion.unwrap_or(self.kind)
            } else {
                self.kind
            },
            Some(h.window_id()),
            vertical,
            docked == Some(true),
            |key, kind| {
                d.rail_enabled(kind)
                    && docked.is_none_or(|placement| placement == self.docked.contains(key))
            },
            move |d, kind, w, cx| d.select_rail(h, id, kind, w, cx),
            cx,
        )
    }

    pub(crate) fn pinned_to(&self, kind: RightTab, id: EntityId) -> bool {
        kind.pin_group()
            .is_some_and(|k| self.pins.get(&k) == Some(&id))
    }
    pub(super) fn set_pin(&mut self, kind: RightTab, pin: Option<EntityId>) {
        let Some(key) = kind.pin_group() else { return };
        if let Some(id) = pin {
            self.pins.insert(key, id);
        } else {
            self.pins.remove(&key);
        }
        self.jump = Arc::new(());
        self.error = None;
    }

    pub(crate) fn is_mentions(&self) -> bool {
        matches!(self.kind, RightTab::Backlinks | RightTab::Mentions)
    }
    pub(crate) fn shows(&self, kind: RightTab) -> bool {
        self.visible && (self.kind == kind || self.companion == Some(kind))
    }
    fn can_pair(&self, d: &Desk, kind: RightTab) -> bool {
        self.kind != kind
            && d.rail_enabled(kind)
            && d.right_tabs()
                .iter()
                .any(|(key, (k, _, _))| *k == kind && self.docked.contains(*key))
    }
    pub(crate) fn report_kind(&self) -> Option<RightTab> {
        if self.is_mentions() {
            Some(self.kind)
        } else {
            self.companion
                .filter(|k| matches!(k, RightTab::Backlinks | RightTab::Mentions))
        }
    }
    pub(crate) fn report(&self, kind: RightTab) -> Option<&backlinks::Panel> {
        if !self.shows(kind) {
            return None;
        }
        match kind {
            RightTab::Backlinks => Some(&self.panel),
            RightTab::Mentions => Some(&self.plain),
            _ => None,
        }
    }
    pub(crate) fn reports(&self) -> impl Iterator<Item = &backlinks::Panel> {
        [RightTab::Backlinks, RightTab::Mentions]
            .into_iter()
            .filter_map(|kind| self.report(kind))
    }
    pub(crate) fn report_by_id(&self, id: EntityId) -> Option<&backlinks::Panel> {
        self.reports().find(|p| p.filter.entity_id() == id)
    }
    pub(crate) fn report_composing(&self, cx: &App) -> bool {
        (self.shows(RightTab::Properties)
            && self.catalog.active
            && self
                .catalog
                .input
                .as_ref()
                .is_some_and(|q| q.read(cx).is_composing()))
            || self.reports().any(|p| p.filter.read(cx).is_composing())
    }
    fn reset_hidden_reports(&mut self) {
        if self.report(RightTab::Backlinks).is_none() {
            self.panel.reset();
        }
        if self.report(RightTab::Mentions).is_none() {
            self.plain.reset();
        }
    }
    pub(super) fn park_suggestions(&mut self) {
        if let Some(p) = self.suggestions.take()
            && !p.draft
        {
            self.index[RightTab::Outgoing].parked_suggestions = Some(p.snapshot());
        }
    }
    pub(super) fn switch(&mut self, kind: RightTab) {
        if kind != RightTab::Outgoing {
            self.park_suggestions();
        }
        self.companion = None;
        self.kind = kind;
        self.jump = Arc::new(());
        self.error = None;
        self.reset_hidden_reports();
    }

    pub(crate) fn id(&self) -> EntityId {
        self.panel.filter.entity_id()
    }
    pub(crate) fn source<'a>(&self, d: &'a Desk, kind: RightTab) -> Option<&'a Tab> {
        let current = || {
            Target::current(d, self.window)?
                .note(d, self.window)
                .map(|(t, _)| t)
        };
        kind.pin_group()
            .and_then(|k| self.pins.get(&k))
            .and_then(|id| d.link_source(*id))
            .or_else(current)
            .filter(|t| !t.opening)
    }
}

impl Desk {
    pub(super) fn window_left_keys(&self) -> Vec<&'static str> {
        self.left_keys()
    }

    pub(super) fn window_left_header(
        &self,
        host_id: WindowId,
        selected: &str,
        view: WeakEntity<Popout>,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let keys = self.window_left_keys();
        let labels = self.sidebar_labels();
        let mut header = div().flex().w_full().h(px(40.)).flex_none().items_center();
        for (index, &key) in keys.iter().enumerate() {
            let (icon, label, cmd) = match key {
                "files" => (Icon::Folder, lang.text("Файлы", "Files"), Cmd::FilesPane),
                "search" => (
                    Icon::Search,
                    lang.text("Поиск по содержимому", "Search vault"),
                    Cmd::Search,
                ),
                "bookmarks" => (
                    Icon::Bookmark,
                    lang.text("Закладки", "Bookmarks"),
                    Cmd::Bookmarks,
                ),
                _ => continue,
            };
            let active = selected == key;
            let hover = self.chrome_hover();
            let window = view.clone();
            let item = div()
                .id(("window-left-tab", index))
                .role(Role::Button)
                .aria_label(label)
                .flex_1()
                .min_w(px(32.))
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .rounded_sm()
                .when(active, |e| e.bg(self.panel_active()))
                .when(!active, |e| e.hover(move |e| e.bg(hover)))
                .child(self.glyph(icon, 16.))
                .when(labels, |item| {
                    item.flex_none()
                        .px_2()
                        .gap_1()
                        .max_w(px(152.))
                        .child(panel_order::caption(label))
                })
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
                .on_click(move |_, w, cx| {
                    let _ = window.update(cx, |p, cx| {
                        if p.left_key() != Some(key) {
                            p.window_command(cmd.clone(), palette::Source::Key(false), w, cx);
                        }
                    });
                });
            header = header.child(self.panel_tab(
                item,
                panel_order::Side::Left,
                key,
                label,
                &keys,
                Some(host_id),
                false,
                cx,
            ));
        }
        self.panel_headers.render(
            self,
            header,
            Some(host_id),
            "navigation",
            &keys,
            keys.iter().position(|key| *key == selected),
            false,
        )
    }

    pub(super) fn has_rail(&self) -> bool {
        self.workspace.backlinks
            || self.workspace.outgoing
            || self.workspace.outline
            || self.workspace.properties
            || self.workspace.footnotes
            || self.workspace.tags
            || self.workspace.recovery_enabled
    }
    pub(super) fn rail_enabled(&self, kind: RightTab) -> bool {
        match kind {
            RightTab::History => self.workspace.recovery_enabled,
            RightTab::Outline => self.workspace.outline,
            RightTab::Footnotes => self.workspace.footnotes,
            RightTab::Tags => self.workspace.tags,
            RightTab::Properties => self.workspace.properties,
            RightTab::Outgoing => self.workspace.outgoing,
            _ => self.workspace.backlinks,
        }
    }
    pub(super) fn default_rail(&self) -> RightTab {
        if self.workspace.backlinks {
            RightTab::Backlinks
        } else if self.workspace.outline {
            RightTab::Outline
        } else if self.workspace.outgoing {
            RightTab::Outgoing
        } else if self.workspace.footnotes {
            RightTab::Footnotes
        } else if self.workspace.properties {
            RightTab::Properties
        } else if self.workspace.tags {
            RightTab::Tags
        } else {
            RightTab::History
        }
    }
    pub(crate) fn rail_by_id(&self, id: EntityId) -> Option<&Rail> {
        self.window_mentions
            .values()
            .find(|r| r.id() == id || r.plain.filter.entity_id() == id)
    }
    pub(super) fn rail_focused(&self, w: &Window, cx: &App) -> bool {
        self.window_mentions
            .get(&w.window_handle().window_id())
            .is_some_and(|r| {
                r.visible
                    && (self.catalog_window_focused(w, cx)
                        || ((r.kind == RightTab::Tags || r.companion == Some(RightTab::Tags))
                            && self.tag_filter_focused(Some(w.window_handle().window_id()), w, cx))
                        || (r
                            .reports()
                            .any(|p| p.filter.read(cx).focus_handle(cx).is_focused(w)))
                        || (r.focused_reference(w, cx).is_some()))
            })
    }
    pub(crate) fn focus_window_note(&self, w: &mut Window, cx: &mut App) {
        let h = w.window_handle();
        let editor = match Target::current(self, h) {
            Some(Target::Editor(_)) => self.window_tab(h).map(|t| t.e.clone()),
            Some(Target::Blank(k)) => self.linked_tab(h, k).and_then(|l| l.editor()),
            None => None,
        };
        if let Some(editor) = editor {
            editor.update(cx, |e, cx| e.focus(w, cx));
        } else {
            w.blur(cx);
        }
    }
    pub(super) fn can_cycle_rail(&self, h: AnyWindowHandle) -> bool {
        if let Some(rail) = self
            .window_mentions
            .get(&h.window_id())
            .filter(|r| r.visible)
        {
            self.adjacent_right_tab(rail.kind, true, |kind| {
                (rail.companion.is_none() || !rail.can_pair(self, kind)) && self.rail_enabled(kind)
            })
            .is_some()
        } else {
            self.has_rail()
        }
    }

    pub(super) fn rail_command(&mut self, cmd: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        if !self.module_available(&cmd)
            || !self.has_window(h)
            || !self.has_rail()
            || self.tag_filter_composing(Some(h.window_id()), cx)
            || self.move_progress.is_some()
        {
            return;
        }
        if matches!(cmd, Cmd::AllProperties | Cmd::Properties) {
            let all = matches!(cmd, Cmd::AllProperties);
            if self
                .window_mentions
                .get(&h.window_id())
                .is_some_and(|r| r.index.composing(cx) || r.report_composing(cx))
            {
                return;
            }
            self.switch_rail(Cmd::Properties, w, cx);
            if let Some(r) = self
                .window_mentions
                .get_mut(&h.window_id())
                .filter(|r| r.shows(RightTab::Properties))
            {
                r.catalog.active = all;
                r.error = None;
            }
            self.sync_window_catalog(w, cx);
            self.sync_rail_index(w, cx);
            if let Some(r) = self
                .window_mentions
                .get(&h.window_id())
                .filter(|r| r.shows(RightTab::Properties))
            {
                let input = if all {
                    r.catalog.input.clone()
                } else {
                    Some(r.index[RightTab::Properties].input.clone())
                };
                if let Some(input) = input {
                    input.update(cx, |q, cx| q.focus(w, cx));
                }
            }
            cx.notify();
            return;
        }
        self.switch_rail(cmd, w, cx)
    }
    fn switch_rail(&mut self, cmd: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        let current = Target::current(self, h)
            .and_then(|target| target.note(self, h))
            .map(|(t, _)| t.e.entity_id());
        let requested = match cmd {
            Cmd::Tags => Some(RightTab::Tags),
            Cmd::History => Some(RightTab::History),
            Cmd::Properties => Some(RightTab::Properties),
            Cmd::Outline => Some(RightTab::Outline),
            Cmd::Footnotes => Some(RightTab::Footnotes),
            Cmd::Outgoing => Some(RightTab::Outgoing),
            Cmd::Unlinked => Some(RightTab::Mentions),
            Cmd::Backlinks => Some(RightTab::Backlinks),
            _ => None,
        };
        if let Some(kind) = requested
            && let Some(r) = self.window_mentions.get(&h.window_id())
            && r.visible
            && r.companion.is_some()
            && r.can_pair(self, kind)
        {
            self.select_rail(h, r.id(), kind, w, cx);
            return;
        }
        let default_kind = self.default_rail();
        if let Cmd::CycleRight(forward) = cmd
            && let Some(r) = self
                .window_mentions
                .get(&h.window_id())
                .filter(|r| r.visible)
        {
            if let Some(kind) = self.adjacent_right_tab(r.kind, forward, |kind| {
                (r.companion.is_none() || !r.can_pair(self, kind)) && self.rail_enabled(kind)
            }) {
                self.select_rail(h, r.id(), kind, w, cx);
            }
            return;
        }
        let rail = self
            .window_mentions
            .entry(h.window_id())
            .or_insert_with(|| Rail {
                window: h,
                docked: Default::default(),
                navigation_percent: 50,
                preferred_companion: None,
                companion: None,
                width: DEFAULT_WIDTH,
                tags: None,
                pins: Default::default(),
                visible: false,
                kind: default_kind,
                index: references::Indices::new(
                    w,
                    cx,
                    Default::default(),
                    None,
                    self.appearance.language,
                ),
                panel: backlinks::Panel::new(w, cx, self.appearance.language),
                plain: backlinks::Panel::new(w, cx, self.appearance.language),
                catalog: Default::default(),
                history: None,
                suggestions: None,
                jump: Arc::new(()),
                error: None,
            });
        if rail.report_composing(cx) || rail.index.composing(cx) {
            return;
        }
        rail.jump = Arc::new(());
        rail.error = None;
        match cmd {
            Cmd::CycleRight(_) => rail.visible = true,
            Cmd::ToggleRight => {
                rail.visible = !rail.visible;
                if !rail.visible {
                    rail.reset_hidden_reports();
                    rail.park_suggestions();
                    self.focus_window_note(w, cx);
                }
            }
            Cmd::LinkedBacklinks => {
                rail.set_pin(RightTab::Backlinks, current);
                rail.visible = true;
                rail.switch(RightTab::Backlinks);
            }
            Cmd::Tags => {
                rail.visible = true;
                rail.switch(RightTab::Tags);
            }
            Cmd::Backlinks
            | Cmd::Unlinked
            | Cmd::History
            | Cmd::Outline
            | Cmd::Footnotes
            | Cmd::Properties
            | Cmd::Outgoing => {
                rail.visible = true;
                rail.switch(match cmd {
                    Cmd::Properties => RightTab::Properties,
                    Cmd::Outline => RightTab::Outline,
                    Cmd::Footnotes => RightTab::Footnotes,
                    Cmd::Outgoing => RightTab::Outgoing,
                    Cmd::Unlinked => RightTab::Mentions,
                    Cmd::History => RightTab::History,
                    _ => RightTab::Backlinks,
                });
            }
            _ => return,
        }
        self.watch_backlinks(cx);
        cx.notify();
    }

    fn select_rail(
        &mut self,
        h: AnyWindowHandle,
        id: EntityId,
        kind: RightTab,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.move_progress.is_some()
            || !self.rail_enabled(kind)
            || self.tag_filter_composing(Some(h.window_id()), cx)
        {
            return;
        }
        let secondary = self
            .window_mentions
            .get(&h.window_id())
            .is_some_and(|r| r.visible && r.companion.is_some() && r.can_pair(self, kind));
        let focused = self.rail_focused(w, cx);
        if let Some(r) = self
            .window_mentions
            .get_mut(&h.window_id())
            .filter(|r| r.id() == id)
        {
            if r.report_composing(cx) || r.index.composing(cx) {
                return;
            }
            if r.kind == kind {
                return;
            }
            if secondary {
                r.preferred_companion = Some(kind);
                self.sync_window_companion(h.window_id(), true, cx);
                if kind == RightTab::Tags {
                    self.focus_tags(Some(h.window_id()), w, cx);
                } else if kind == RightTab::History {
                    if focused {
                        self.focus_window_note(w, cx);
                    }
                } else if let Some(rail) = self.window_mentions.get(&h.window_id()) {
                    if kind == RightTab::Properties && rail.catalog.active {
                        if let Some(input) = rail.catalog.input.clone() {
                            input.update(cx, |q, cx| q.focus(w, cx));
                        }
                    } else if let Some(report) = rail.report(kind) {
                        if report.show_filter {
                            report.filter.update(cx, |q, cx| q.focus(w, cx));
                        } else if focused {
                            self.focus_window_note(w, cx);
                        }
                    } else {
                        rail.index[kind].input.update(cx, |q, cx| q.focus(w, cx));
                    }
                }
                cx.notify();
                return;
            }
            r.switch(kind);
            if focused {
                self.focus_window_note(w, cx);
            }
            self.watch_backlinks(cx);
            cx.notify();
        }
    }

    pub(crate) fn place_window_inspector(
        &mut self,
        id: WindowId,
        key: &'static str,
        docked: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if w.window_handle().window_id() != id
            || !self.has_window(w.window_handle())
            || !self
                .right_tabs()
                .iter()
                .any(|(k, (tab, _, _))| *k == key && self.rail_enabled(*tab))
        {
            return Err("Inspector tab unavailable in this window");
        }
        let moved = self
            .right_tabs()
            .into_iter()
            .find(|(k, _)| *k == key)
            .map(|(_, (k, _, _))| k);
        let rail = self
            .window_mentions
            .get_mut(&id)
            .filter(|r| r.visible)
            .ok_or("Inspector closed")?;
        if rail.docked.contains(key) == docked {
            return Err("Inspector already on this side");
        }
        if docked {
            rail.docked.insert(key.into());
            rail.preferred_companion = moved;
            // Opening navigation can call back into Desk. Wait until the current
            // borrow ends and recheck that the same window still owns this tab.
            let expected = rail.id();
            w.defer(cx, move |w, cx| {
                let Ok(view) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
                    return;
                };
                view.update(cx, |p, cx| {
                    if p.left_key().is_none()
                        && p.desk
                            .read_with(cx, |d, _| {
                                d.window_mentions.get(&id).is_some_and(|r| {
                                    r.id() == expected && r.visible && r.docked.contains(key)
                                })
                            })
                            .unwrap_or(false)
                    {
                        p.left_command(Cmd::ToggleLeft, w, cx);
                        cx.notify();
                    }
                });
            });
        } else {
            rail.docked.remove(key);
            if rail.preferred_companion == moved {
                rail.preferred_companion = None;
            }
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn sync_window_companion(
        &mut self,
        id: WindowId,
        navigation: bool,
        cx: &mut Context<Self>,
    ) {
        if self
            .window_mentions
            .get(&id)
            .is_some_and(|r| !self.rail_enabled(r.kind))
            && self.has_rail()
        {
            let kind = self.default_rail();
            self.window_mentions.get_mut(&id).unwrap().switch(kind);
            self.watch_backlinks(cx);
        }
        let Some(r) = self.window_mentions.get(&id) else {
            return;
        };
        let next = if navigation && r.visible && self.rail_enabled(r.kind) && !r.is_docked(self) {
            r.preferred_companion
                .filter(|k| r.can_pair(self, *k))
                .or_else(|| {
                    self.right_tabs()
                        .into_iter()
                        .map(|(_, (k, _, _))| k)
                        .find(|k| r.can_pair(self, *k))
                })
        } else {
            None
        };
        if next == r.companion {
            return;
        }
        let rail = self.window_mentions.get_mut(&id).unwrap();
        let old = rail.companion;
        rail.companion = next;
        if [old, next]
            .into_iter()
            .flatten()
            .any(|k| matches!(k, RightTab::Backlinks | RightTab::Mentions))
        {
            rail.jump = Arc::new(());
            rail.error = None;
            rail.reset_hidden_reports();
            self.watch_backlinks(cx);
        }
    }

    pub(super) fn arrange_window_panels(
        &self,
        h: AnyWindowHandle,
        navigation: Option<Div>,
        body: Option<AnyElement>,
        secondary: Option<AnyElement>,
        cx: &Context<Self>,
    ) -> (Option<Div>, Option<AnyElement>) {
        let Some(left) = navigation else {
            return (None, body);
        };
        let Some(rail) = self
            .window_mentions
            .get(&h.window_id())
            .filter(|r| body.is_some() && !r.docked.is_empty())
        else {
            return (Some(left), body);
        };
        let column = div()
            .flex()
            .flex_col()
            .flex_none()
            .min_h_0()
            .h_full()
            .bg(self.panel());
        if let Some(extra) = secondary {
            let column = column.child(left.h(relative(f32::from(rail.navigation_percent) / 100.)));
            let split = self
                .navigation_divider(column, Some(h.window_id()), cx)
                .child(div().flex_1().min_h_0().overflow_hidden().child(extra));
            return (Some(split), body);
        }
        if !rail.is_docked(self) {
            if !rail.has_tabs(self, true) {
                return (Some(left), body);
            }
            return (
                Some(
                    column
                        .child(left.flex_1())
                        .child(rail.header(self, Some(true), false, cx)),
                ),
                body,
            );
        }
        let column = column.child(left.h(relative(f32::from(rail.navigation_percent) / 100.)));
        let split = self
            .navigation_divider(column, Some(h.window_id()), cx)
            .child(div().flex_1().min_h_0().overflow_hidden().children(body));
        let strip = rail
            .has_tabs(self, false)
            .then(|| rail.header(self, Some(false), true, cx).into_any_element());
        (Some(split), strip)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn mention_rail(
        &self,
        h: AnyWindowHandle,
        host: AnyWindowHandle,
        reader: Option<&reader::Reader>,
        query: &str,
        navigation: bool,
        widths: [Pixels; 2],
        secondary: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let lang = self.appearance.language;
        let rail = self
            .window_mentions
            .get(&h.window_id())
            .filter(|r| r.visible && self.rail_enabled(r.kind))?;
        let id = rail.id();
        let kind = if secondary {
            rail.companion?
        } else {
            rail.kind
        };
        let all = kind == RightTab::Properties && rail.catalog.active;
        let source = rail.source(self, kind);
        let note = source.map(|t| t.e.entity_id());
        let pinned = note.is_some_and(|id| rail.pinned_to(kind, id));
        let hover = self.selected();
        let accent = self.accent();
        let button = move |key: &'static str, label: &'static str| {
            div()
                .id(key)
                .role(Role::Button)
                .cursor_pointer()
                .rounded_sm()
                .px_1()
                .py_1()
                .hover(move |b| b.bg(hover))
                .child(label)
        };
        let docked = secondary || navigation && rail.is_docked(self);
        let width = if docked { widths[0] } else { widths[1] };
        let tabs = rail.header(self, navigation.then_some(docked), false, cx);
        let header = div()
            .flex()
            .items_center()
            .gap_1()
            .justify_end()
            .when_some(
                note.filter(|_| kind != RightTab::Tags && !all),
                |row, note| {
                    row.child(
                        button(
                            if secondary {
                                "refs-secondary-pin"
                            } else {
                                "refs-pin"
                            },
                            if pinned {
                                lang.text("Открепить", "Unpin")
                            } else {
                                lang.text("Закрепить", "Pin")
                            },
                        )
                        .on_click(cx.listener(move |d, _, _, cx| {
                            if !d
                                .rail_by_id(id)
                                .filter(|r| r.shows(kind) && r.pinned_to(kind, note) == pinned)
                                .and_then(|r| r.source(d, kind))
                                .is_some_and(|t| t.e.entity_id() == note)
                            {
                                return;
                            }
                            if let Some(r) = d.window_mentions.get_mut(&h.window_id()) {
                                r.set_pin(kind, (!pinned).then_some(note));
                            }
                            d.watch_backlinks(cx);
                            cx.notify();
                        })),
                    )
                },
            )
            .when(!secondary, |row| {
                row.child(
                    button("refs-close", "×")
                        .aria_label(lang.text("Закрыть панель заметки", "Close note sidebar"))
                        .on_click(
                            cx.listener(|d, _, w, cx| d.rail_command(Cmd::ToggleRight, w, cx)),
                        ),
                )
            });
        let mut body = div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .relative()
            .flex_none()
            .w(width)
            .overflow_hidden()
            .when(self.sidebars_swapped(), |body| body.border_r_1())
            .when(!self.sidebars_swapped(), |body| body.border_l_1())
            .border_color(hover)
            .bg(self.panel())
            .p_2()
            .text_xs()
            .gap_1()
            .child(tabs)
            .child(header);
        if kind == RightTab::Properties {
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        button("window-note-properties", lang.text("Заметка", "Note"))
                            .when(!all, |d| d.bg(hover))
                            .on_click(
                                cx.listener(|d, _, w, cx| d.rail_command(Cmd::Properties, w, cx)),
                            ),
                    )
                    .child(
                        button(
                            "window-all-properties",
                            lang.text("Все свойства", "All properties"),
                        )
                        .when(all, |d| d.bg(hover))
                        .on_click(
                            cx.listener(|d, _, w, cx| d.rail_command(Cmd::AllProperties, w, cx)),
                        ),
                    ),
            );
        }
        if all {
            let (controls, rows, scroll) =
                self.catalog_view_for(Some(h.window_id()), &rail.catalog, cx);
            if let Some(error) = &rail.error {
                body = body.child(error.clone());
            }
            body = body.child(controls).child(
                div()
                    .id(("window-catalog", id))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .child(rows),
            );
        } else if kind == RightTab::Tags {
            if let Some(panel) = &self.tags {
                body = body.child(self.tag_view(panel, Some(h.window_id()), query, cx));
            }
        } else if let Some(t) = source {
            let path = t.n.path.clone();
            body = body.child(div().truncate().text_color(accent).child(path.clone()));
            if kind == RightTab::History {
                body = body.child(self.window_history_view(h, rail, cx));
            } else if !matches!(kind, RightTab::Backlinks | RightTab::Mentions) {
                body = body.child(self.reference_view(h, host, rail, kind, t, reader, cx));
            } else if let Some(report) = rail.report(kind).filter(|p| p.target == path) {
                let id = report.filter.entity_id();
                if let Some(error) = &rail.error {
                    body = body.child(div().child(error.clone()));
                }
                body = body.child(
                    div()
                        .id(("window-refs", id))
                        .min_h_0()
                        .flex_1()
                        .overflow_y_scroll()
                        .track_scroll(&report.scroll)
                        .child(self.mentions_at(Some(id), report, Some(host), cx)),
                );
            } else {
                body = body.child(lang.text("Обновление ссылок…", "Updating links…"));
            }
        } else {
            body = body.child(lang.text(
                "Откройте заметку для просмотра ссылок",
                "Open a note to see links",
            ));
        }
        if docked {
            return Some(body.h_full().into_any_element());
        }
        let owner = cx.weak_entity();
        let swapped = self.sidebars_swapped();
        let divider = div()
            .id(("window-panel-divider", id))
            .absolute()
            .when(swapped, |bar| bar.right_0())
            .when(!swapped, |bar| bar.left_0())
            .top_0()
            .h_full()
            .w(px(5.))
            .cursor(CursorStyle::ResizeColumn)
            .hover(move |d| d.bg(accent))
            .tooltip(move |w, cx| {
                gpui_component::tooltip::Tooltip::new(lang.text(
                    "Изменить ширину · Двойной щелчок для сброса",
                    "Resize · Double-click to reset",
                ))
                .build(w, cx)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |d, e: &MouseDownEvent, w, cx| {
                    if e.click_count == 2 {
                        d.resize_rail(h, id, DEFAULT_WIDTH, w, cx);
                        cx.stop_propagation();
                    }
                }),
            )
            .on_drag(Divider(id), |drag, _, _, cx| cx.new(|_| *drag))
            .on_drag_move::<Divider>(move |event, w, cx| {
                if w.window_handle() != h || event.drag(cx).0 != id {
                    return;
                }
                let x = event.event.position.x;
                let requested = if swapped {
                    x
                } else {
                    w.viewport_size().width - x
                } + px(2.5);
                let width = f32::from(requested).round().clamp(160., 600.) as u16;
                let _ = owner.update(cx, |d, cx| d.resize_rail(h, id, width, w, cx));
            });
        Some(body.child(divider).into_any_element())
    }

    fn resize_rail(
        &mut self,
        h: AnyWindowHandle,
        id: EntityId,
        width: u16,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(r) = self.window_mentions.get_mut(&h.window_id())
            && r.id() == id
            && r.visible
            && r.width != width
        {
            r.width = width;
            w.refresh();
            cx.notify();
        }
    }
}

impl Desk {
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn open_rail_hit(
        &mut self,
        host: AnyWindowHandle,
        id: EntityId,
        stamp: Arc<()>,
        path: String,
        hit: Option<vault::SearchHit>,
        opening: crate::search_panel::SearchOpen,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        let h = w.window_handle();
        let Some(target) = Target::current(self, h) else {
            return;
        };
        let serial = match target {
            Target::Blank(k) => self.linked_tab(h, k).map(|l| l.visit_id),
            _ => None,
        };
        let Some(rail) = self.rail_by_id(id) else {
            return;
        };
        let Some(report) = rail.report_by_id(id) else {
            return;
        };
        if rail.window != h
            || !rail.visible
            || self.jump_busy(cx)
            || !Arc::ptr_eq(&stamp, &report.stamp)
            || rail.report_composing(cx)
        {
            return;
        }
        let Some(source) = rail
            .source(self, RightTab::Backlinks)
            .filter(|t| t.n.path == report.target)
            .map(|t| t.e.entity_id())
        else {
            return;
        };
        let task = hit
            .as_ref()
            .filter(|_| self.v.contains_note(&path))
            .map(|hit| WindowHit::start(self, path.clone(), hit.clone(), cx));
        let token = Arc::new(());
        let Some(rail) = self.window_mentions.get_mut(&h.window_id()) else {
            return;
        };
        rail.jump = token.clone();
        rail.error = None;
        let group = Arc::downgrade(&self.main_links[0].group);
        let focus = w.focused(cx);
        let vault = Arc::downgrade(&self.v);
        cx.spawn(async move |this,cx|{
            let checked=match task {Some(job)=>Some(job.await),None=>None};
            let _=host.update(cx,|_,main,cx|{
                let _=this.update(cx,|d,cx|{
                    if !d.backlink_current(Some(id), &stamp, cx) { return; }
                    let Some(rail)=d.rail_by_id(id) else{return;};
                    let Some(report)=rail.report_by_id(id) else{return;};
                    if !vault.ptr_eq(&Arc::downgrade(&d.v)) || !rail.visible || !d.workspace.backlinks || !d.has_window(h) || d.jump_busy(cx)
                        || d.rename.is_some() || d.picker.is_some() || d.deleting.is_some()
                        || !Arc::ptr_eq(&token,&rail.jump)||!Arc::ptr_eq(&stamp,&report.stamp)
                        || rail.report_composing(cx)
                        || !rail.source(d, RightTab::Backlinks).is_some_and(|t|t.e.entity_id()==source && t.n.path==report.target)
                        || Target::current(d,h)!=Some(target)
                        || matches!(target,Target::Blank(k) if d.linked_tab(h,k).map(|l|l.visit_id)!=serial)
                        || !h.update(cx,|_,win,cx|win.is_window_active() && win.focused(cx)==focus).unwrap_or(false)
                    {return;}
                    if opening.file_placement(&d.v, &path) {
                        if !group.ptr_eq(&Arc::downgrade(&d.main_links[0].group)) || d.mcp_dialog_open() {
                            return;
                        }
                        if d.place_file_result(&path, hit.as_ref(), opening,
                            crate::search_navigation::ResultOrigin::Backlink(Some(id), stamp.clone()), main, cx)
                        {
                            return;
                        }
                    }
                    let result = if let crate::search_panel::SearchOpen::Place(place) = opening {
                        if hit.is_some() && checked.is_none() { return; }
                        d.place_search_result(&path, place, checked, main, cx)
                            .map(|_| if opening != crate::search_panel::SearchOpen::WINDOW { main.activate_window(); })
                    } else {
                        let duplicate = opening == crate::search_panel::SearchOpen::Duplicate;
                        search::open_result(d,h,path,hit,checked,duplicate,false,main,cx)
                    };
                    if let Err(message)=result && let Some(r)=d.window_mentions.get_mut(&h.window_id()){
                        r.error=Some(message);
                    }
                    cx.notify();
                });
            });
        }).detach();
    }
}
