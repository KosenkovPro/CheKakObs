type NoteHighlights = (Arc<vault::LiveNotes>, Vec<(usize, usize)>, u64);

use super::*;
use crate::reading::colors;
use gpui_component::input::{Rope, TextDecoration};
use ropey::{LineType, extra::esoterica::ropes_are_instances};
use std::{cell::RefCell, ops::Range, rc::Rc};
use vault::{Format, LiveStyle};

#[path = "live_folds.rs"]
mod folds;
pub(crate) use folds::IndentInfo;
#[path = "linked_styles.rs"]
mod linked_styles;
#[path = "mirror_cards.rs"]
mod mirror_cards;
pub(super) use linked_styles::{LinkedForm, LinkedSource, LinkedStyles};
pub(crate) use mirror_cards::MirrorCards;
pub(crate) use mirror_cards::WindowRequest as MirrorWindowRequest;
#[path = "bracket_layer.rs"]
mod bracket_layer;
#[path = "live_callouts.rs"]
pub(super) mod callouts;
#[path = "table_grips.rs"]
pub(super) mod grips;
#[path = "hover_regions.rs"]
pub(crate) mod hover_regions;
#[path = "live_pdf.rs"]
pub(super) mod pdfs;
#[path = "live_video.rs"]
pub(super) mod video;
use bracket_layer::BracketLayer;
#[path = "selection_matches.rs"]
pub(crate) mod selection_matches;
use selection_matches::MatchLayer;

struct Snapshot {
    link_index: std::sync::Weak<Vault>,
    brackets: Option<vault::BracketIndex>,
    panels: Arc<[callouts::Panel]>,
    digest: [u8; 32],
    waiting_folds: folds::DeferredFolds,
    code: Arc<Vec<vault::EditorCode>>,
    code_ready: bool,
    code_window: Range<usize>,
    projected: bool,
    setext: Vec<(Range<usize>, usize)>,
    window: Range<usize>,
    tables: Arc<Vec<vault::MarkdownRow>>,
    aligned: RefCell<live_table::Layout>,
    dimensions: Option<(usize, usize)>,
    folds: Vec<folds::Fold>,
    sections: Arc<Vec<vault::SectionFold>>,
    suppressed: Vec<usize>,
    folding: vault::Folding,
    properties_label: Option<String>,
    hovered_list: Option<usize>,
    fold_press: Option<(usize, Point<Pixels>, bool)>,
    source: Rope,
    media: live_media::Sources,
    spans: Spans,
    inline_index: vault::InlineIndex,
    items: Vec<vault::LiveListItem>,
    list_rows: Arc<[usize]>,
    paragraph_rows: Arc<[Range<usize>]>,
    heading_rows: Arc<[(usize, usize, bool)]>,
    indents: Arc<[(Range<usize>, usize)]>,
    parts: projection::Parts,
    active: Vec<Range<usize>>,
    press: Option<InlinePress>,
}
impl Snapshot {
    fn preview_ranges(&self, media: &live_media::Media) -> Vec<gpui_component::input::FoldRange> {
        use gpui_component::input::FoldRange;
        let mut ranges: Vec<_> = media
            .blocks
            .borrow()
            .iter()
            .filter(|b| b.first < b.last)
            .map(|b| FoldRange::new(b.first, b.last + 1))
            .collect();
        // Keep every title line. Only the underline is hidden, and only
        // while all cursors and selections are outside the whole heading.
        for (span, row) in &self.setext {
            if !self
                .active
                .iter()
                .any(|a| a.start < span.end && span.start < a.end)
            {
                ranges.push(FoldRange::new(row - 1, row + 1));
            }
        }
        ranges.sort_unstable_by_key(|r| r.start_line);
        ranges
    }

    // A picture replaces only its own Markdown delimiters. Keep table
    // alignment, math and adjacent formatting outside that projection.
    fn can_replace_picture(&self, r: &Range<usize>) -> bool {
        let figures = &self.media.figures;
        let first = self.parts.partition_point(|(p, _)| p.end <= r.start);
        figures
            .get(figures.partition_point(|f| f.range.end <= r.start))
            .is_none_or(|f| f.range.start >= r.end)
            && self.parts[first..]
                .iter()
                .take_while(|(p, _)| p.start < r.end)
                .all(|(p, _)| r.start <= p.start && p.end <= r.end)
    }
    fn update_rules(
        &self,
        inline_media: &live_media::Media,
        elements: &projection::Parts,
        light: bool,
    ) {
        // Only project a divider when its entire marker survived the
        // active-line, media and visible-window filters above.
        let mut rules = inline_media.rules.borrow_mut();
        rules.clear();
        let mut icons = inline_media.callout_icons.borrow_mut();
        icons.clear();
        let mut tasks = inline_media.tasks.borrow_mut();
        tasks.clear();
        for (range, glyph) in elements {
            if matches!(glyph, Some('☐' | '☑' | '\u{2003}')) {
                if *glyph == Some('\u{2003}') {
                    let from = range.start.saturating_sub(1);
                    let at = self.spans.partition_point(|(r, _)| r.start < from);
                    if let Some((_,LiveStyle::Callout{row,kind,identifier,..})) = self.spans[at..].iter()
                        .take_while(|(r,_)|r.start<=range.start)
                        .find(|(r,style)| r.end==range.end && matches!(style,
                            LiveStyle::Callout{kind,glyph:Some(ch),..} if *ch==vault::callout_icon(kind))) {
                        icons.push(callouts::IconSlot{
                            row:*row,range:range.clone(),
                            icon:colors::callout_icon(light,identifier,kind),
                            color:reading::callout_color(kind,identifier,light),
                        });
                        continue;
                    }
                }
                let first = self.spans.partition_point(|(r, _)| r.start < range.start);
                if let Some((_, LiveStyle::Task(done))) = self.spans[first..]
                    .iter()
                    .take_while(|(r, _)| r.start == range.start)
                    .find(|(r, kind)| r == range && matches!(kind, LiveStyle::Task(_)))
                {
                    tasks.push(live_media::TaskBox {
                        row: self.source.byte_to_line_idx(range.start, LineType::LF),
                        marker: range.start,
                        done: *done,
                        light,
                    });
                }
                continue;
            }
            if *glyph != Some(' ') {
                continue;
            }
            let first = self.spans.partition_point(|(r, _)| r.start < range.start);
            if self.spans[first..]
                .iter()
                .take_while(|(r, _)| r.start == range.start)
                .any(|(r, kind)| r == range && matches!(kind, LiveStyle::HorizontalRule))
            {
                let row = self.source.byte_to_line_idx(range.start, LineType::LF);
                rules.push(live_media::Rule {
                    row,
                    line_start: self.source.line_to_byte_idx(row, LineType::LF),
                    marker: range.start,
                    color: reading::rule_color(light),
                });
            }
        }
    }

    fn style_task_labels(
        &self,
        media: &live_media::Media,
        styles: &mut Vec<TextDecoration>,
        light: bool,
    ) {
        let tasks = media.tasks.borrow();
        if !tasks.iter().any(|t| t.done) {
            return;
        }
        let color = colors::completed_task(light);
        let strikethrough = colors::task_strike(light);
        // Only projected tasks participate. Editing a task exposes its original Markdown.
        // Apply the base color before the more specific link, tag and code spans.
        let mut labels = Vec::new();
        for task in tasks.iter().filter(|t| t.done) {
            let from = task.marker + 3;
            let to = self
                .source
                .line_to_byte_idx(task.row + 1, LineType::LF)
                .min(self.source.len());
            if from < to {
                let mut end = to;
                for suffix in ["\n", "\r"] {
                    if end > from
                        && self
                            .source
                            .try_slice(end - 1..end)
                            .is_ok_and(|s| s == suffix)
                    {
                        end -= 1;
                    }
                }
                if from < end {
                    labels.push(TextDecoration::new(
                        from..end,
                        HighlightStyle {
                            color: Some(color.into()),
                            strikethrough,
                            ..Default::default()
                        },
                    ));
                }
            }
        }
        if !labels.is_empty() {
            labels.append(styles);
            labels.sort_by_key(|s| s.range.start);
            *styles = labels;
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    fn install_elements(
        &self,
        media: &live_media::Media,
        mut elements: projection::Parts,
        window: &Range<usize>,
        active: Option<&[Range<usize>]>,
        light: bool,
        font: u8,
        state: &mut EditorState,
        cx: &mut Context<EditorState>,
    ) {
        let style = colors::tasks(light);
        let mut markers = media.markers.borrow_mut();
        let previous = std::mem::take(&mut *markers);
        let mut labels = Vec::new();
        if let Some(active) = active
            && (style.numbering.is_some() || reading::lists::bullet(style, font as f32).is_some())
        {
            let from = self.spans.partition_point(|(r, _)| r.start < window.start);
            let inline = media.inline.borrow();
            let blocks = media.blocks.borrow();
            for (r, kind) in self.spans[from..]
                .iter()
                .take_while(|(r, _)| r.start < window.end)
            {
                if !matches!(kind, LiveStyle::Bullet(_) | LiveStyle::OrderedMarker)
                    || active.iter().any(|a| a.start < r.end && r.start < a.end)
                    || inline
                        .get(inline.partition_point(|i| i.range.end <= r.start))
                        .is_some_and(|i| i.range.start < r.end)
                    || blocks
                        .get(blocks.partition_point(|b| b.header.end <= r.start))
                        .is_some_and(|b| b.header.start < r.end)
                {
                    continue;
                }
                let index = elements.partition_point(|(p, _)| p.end <= r.start);
                let overlap = elements.get(index).filter(|(p, _)| p.start < r.end);
                let (text, dot) = match kind {
                    LiveStyle::Bullet(ch)
                        if overlap.is_some_and(|(p, g)| p == r && *g == Some(*ch)) =>
                    {
                        let Some(dot) = reading::lists::bullet(style, font as f32) else {
                            continue;
                        };
                        (SharedString::from(" "), Some(dot))
                    }
                    LiveStyle::OrderedMarker if overlap.is_none() => {
                        let Some(numbering) = style.numbering else {
                            continue;
                        };
                        let Some(n) = self
                            .items
                            .binary_search_by_key(&r.start, |i| i.marker.start)
                            .ok()
                            .and_then(|i| self.items[i].ordinal)
                        else {
                            continue;
                        };
                        let label = numbering.label(n);
                        (label.into(), None)
                    }
                    _ => continue,
                };
                let row = self.source.byte_to_line_idx(r.start, LineType::LF);
                let marker = projection::ListLabel {
                    // A color-only update may reuse the previously shaped row.
                    projected: previous
                        .binary_search_by_key(&r.start, |m| m.range.start)
                        .ok()
                        .is_some_and(|i| {
                            previous[i].range == *r
                                && previous[i].text == text
                                && previous[i].projected.get()
                        })
                        .into(),
                    range: r.clone(),
                    row,
                    text,
                    dot,
                    light,
                    folded: state.display_map().is_folded_at(row),
                };
                labels.push((r.clone(), marker.text.clone(), marker.width()));
                markers.push(marker);
            }
            elements.retain(|(r, _)| {
                markers
                    .binary_search_by_key(&r.start, |m| m.range.start)
                    .is_err()
            });
        }
        drop(markers);
        state.set_projected_labels(elements, labels, cx);
    }

    fn elements(&self, media: &live_media::Media) -> projection::Parts {
        let inline = media.inline.borrow();
        let blocks = media.blocks.borrow();
        let first = self
            .parts
            .partition_point(|(p, _)| p.end <= self.window.start);
        self.parts[first..]
            .iter()
            .take_while(|(p, _)| p.start < self.window.end)
            .filter(|(r, _)| {
                !self
                    .active
                    .iter()
                    .any(|a| a.start < r.end && r.start < a.end)
                    && inline
                        .get(inline.partition_point(|i| i.range.end <= r.start))
                        .is_none_or(|i| i.range.start >= r.end)
                    && blocks
                        .get(blocks.partition_point(|b| b.header.end <= r.start))
                        .is_none_or(|b| b.header.start >= r.end)
            })
            // Keep the measured wrap advance in sync with projection::project.
            .map(|(r, glyph)| (r.clone(), glyph.map(projection::measure_as)))
            .collect()
    }
}
pub(super) struct Index(
    Rc<RefCell<Option<Snapshot>>>,
    pub(super) Rc<live_media::Media>,
    Rc<RefCell<folds::Choices>>,
    pub(super) RefCell<Option<WeakEntity<table_size::Picker>>>,
    Rc<RefCell<Option<(u64, vault::EditorFolds)>>>,
);
impl Index {
    pub(super) fn with_brackets<T>(
        &self,
        editor: &EditorState,
        action: impl FnOnce(&vault::BracketIndex) -> Option<T>,
    ) -> Option<T> {
        let model = self.0.borrow();
        if let Some(snapshot) = model
            .as_ref()
            .filter(|s| ropes_are_instances(&s.source, editor.text()))
        {
            return action(snapshot.brackets.as_ref()?);
        }
        // A command can arrive before the first background Markdown pass.
        // Never reuse another revision or parse a large document on the UI thread.
        if editor.text().len() > 128 * 1024 {
            return None;
        }
        action(&vault::BracketIndex::build(&editor.value())?)
    }

    pub(super) fn inline_destination(
        &self,
        writer: &EditorState,
        field: &EditorState,
        action: vault::InlineJump,
    ) -> vault::Result<vault::InlineDestination> {
        let selections = field.selections();
        // Mirrors have their own Rope. linked_input has checked that its
        // text equals the writer's committed version, with no pending IME.
        if let Some(snapshot) = self.0.borrow().as_ref()
            && ropes_are_instances(&snapshot.source, writer.text())
            && (std::ptr::eq(writer, field) || writer.text() == field.text())
        {
            return snapshot.inline_index.destination(action, &selections);
        }
        // The asynchronous snapshot may still refer to the preceding edit.
        action.destination(&field.value(), &selections)
    }

    #[cfg(all(test, windows))]
    pub(super) fn card_text_contains(&self, text: &str) -> bool {
        self.0
            .borrow()
            .as_ref()
            .and_then(|s| s.media.notes.as_ref())
            .is_some_and(|notes| {
                notes
                    .cards
                    .iter()
                    .flat_map(|c| &c.rows)
                    .any(|row| row.text.contains(text))
            })
    }
    #[cfg(all(test, windows))]
    pub(super) fn tail_for_test(&self, len: usize) -> bool {
        self.0
            .borrow()
            .as_ref()
            .is_some_and(|s| s.window.start > 0 && s.window.end == len)
    }
    #[cfg(all(test, windows))]
    pub(super) fn current_for_test(&self, editor: &EditorState) -> bool {
        self.0
            .borrow()
            .as_ref()
            .is_some_and(|s| ropes_are_instances(editor.text(), &s.source) && !s.active.is_empty())
    }
    pub(super) fn dimensions(&self, editor: &EditorState) -> Option<(usize, usize)> {
        self.0
            .borrow()
            .as_ref()
            .filter(|s| ropes_are_instances(editor.text(), &s.source))?
            .dimensions
    }
    pub(super) fn in_cell(&self, editor: &EditorState) -> bool {
        let at = editor.selected_range().start;
        if let Some(snapshot) = self
            .0
            .borrow()
            .as_ref()
            .filter(|s| ropes_are_instances(editor.text(), &s.source))
        {
            return vault::in_cell(&snapshot.tables, at);
        }
        // While the asynchronous projection catches up, avoid parsing a large
        // note for Enter in prose. A one-column header can lack its own pipe.
        let text = editor.text();
        if !possible_table_cell(text, at) {
            return false;
        }
        vault::in_cell(&vault::markdown_rows(&editor.value()), at)
    }
    pub(super) fn next_cell(&self, state: &EditorState, back: bool) -> Option<live_table::Step> {
        let rope = state.text();
        let current = self.0.borrow();
        if let Some(s) = current
            .as_ref()
            .filter(|s| ropes_are_instances(rope, &s.source))
        {
            return live_table::editor_next(state, &s.tables, &self.1, back);
        }
        live_table::editor_next(
            state,
            &vault::markdown_rows(&rope.to_string()),
            &self.1,
            back,
        )
    }
    // When the two views show the same note, the editor owning the undo
    // stack stays in place. Move the fold choices with the physical panes.
    pub(super) fn exchange_folds(
        &self,
        previous: &Self,
        next: &Self,
        editor: &Entity<EditorState>,
        cx: &mut Context<Desk>,
    ) {
        self.2.swap(&next.2);
        previous.2.swap(&self.2);
        if let Some(s) = self.0.borrow_mut().as_mut()
            && !s.folds.is_empty()
            && ropes_are_instances(editor.read(cx).text(), &s.source)
        {
            editor.update(cx, |e, cx| s.install(e, &mut self.2.borrow_mut(), cx));
        }
    }
}
pub(super) struct Surface<'a> {
    pub(super) path: &'a str,
    live: &'a Index,
    pub(super) e: &'a Entity<EditorState>,
    pub(super) reading: bool,
    pub(super) target: PaneTarget,
}
#[path = "live_card_menu.rs"]
mod card_menu;
pub(super) use card_menu::CardCommand;

impl Surface<'_> {
    pub(super) fn move_table_selection(
        &self,
        key: live_table::CellKey,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        if self.reading {
            return false;
        }
        let target = {
            let state = self.e.read(cx);
            let current = self.live.0.borrow();
            let Some(snapshot) = current
                .as_ref()
                .filter(|s| s.projected && ropes_are_instances(state.text(), &s.source))
            else {
                return false;
            };
            live_table::cell_target(state, &snapshot.tables, key, &self.live.1, w, cx)
        };
        let Some(target) = target else { return false };
        live_table::select_target(self.e, target, &self.live.1, w, cx);
        true
    }

    fn press_block(&self, ev: &MouseDownEvent, cx: &App) -> bool {
        let media = &self.live.1;
        media.pressed.set(None);
        if ev.button != MouseButton::Left
            || ev.modifiers != Modifiers::default()
            || self.e.read(cx).is_composing()
        {
            return false;
        }
        let Some(at) = media.hit(ev.position) else {
            return false;
        };
        media.pressed.set(Some((ev.position, at)));
        true
    }
    fn release_block(&self, ev: &MouseUpEvent, w: &mut Window, cx: &mut Context<Desk>) -> bool {
        let media = &self.live.1;
        let Some((pos, at)) = media.pressed.take() else {
            return false;
        };
        if ev.button == MouseButton::Left
            && ev.modifiers == Modifiers::default()
            && (pos.x - ev.position.x).abs() <= px(3.)
            && (pos.y - ev.position.y).abs() <= px(3.)
            && media.hit(ev.position) == Some(at)
            && !self.e.read(cx).is_composing()
            && self
                .live
                .0
                .borrow()
                .as_ref()
                .is_some_and(|s| ropes_are_instances(&s.source, self.e.read(cx).text()))
        {
            self.e.update(cx, |editor, cx| {
                editor.focus(w, cx);
                editor.set_selected_range(at..at, cx);
            });
            cx.notify();
        }
        true
    }
    pub(super) fn visit_figures(
        &self,
        include_cards: bool,
        add: &mut impl FnMut(&vault::Figure, bool),
    ) {
        if let Some(s) = self.live.0.borrow().as_ref() {
            let editing = |range: &Range<usize>| {
                s.active
                    .iter()
                    .any(|a| a.start < range.end && range.start < a.end)
            };
            for f in &s.media.figures {
                add(&f.figure, editing(&f.range));
            }
            if include_cards && let Some(notes) = &s.media.notes {
                for card in &notes.cards {
                    let hidden = editing(&card.range);
                    for (_, asset) in card
                        .page_rows(s.media.card_page(card))
                        .iter()
                        .flat_map(|r| &r.assets)
                    {
                        if let vault::LiveAsset::Formula(f) = asset {
                            add(f, hidden)
                        }
                    }
                }
            }
        }
    }
    pub(super) fn live_paths(&self, v: &Arc<vault::Vault>, include_cards: bool) -> Vec<String> {
        let mut current = self.live.0.borrow_mut();
        let Some(snapshot) = current.as_mut() else {
            return vec![];
        };
        snapshot.media.resolve(v, self.path, &snapshot.tables);
        snapshot
            .media
            .pictures
            .iter()
            .map(|(_, _, p)| &p.path)
            .chain(
                snapshot
                    .media
                    .notes
                    .iter()
                    .filter(|_| include_cards)
                    .flat_map(|n| &n.cards)
                    .flat_map(|card| card.page_rows(snapshot.media.card_page(card)))
                    .flat_map(|r| &r.assets)
                    .filter_map(|(_, key)| {
                        if let vault::LiveAsset::Picture(p) = key {
                            Some(&p.path)
                        } else {
                            None
                        }
                    }),
            )
            .take(256)
            .cloned()
            .collect()
    }
}
impl Desk {
    pub(crate) fn note_live(&self, tab: &Tab) -> bool {
        tab.live_override.unwrap_or(self.workspace.live)
    }

    pub(crate) fn active_live(&self) -> bool {
        self.tabs
            .get(self.active)
            .is_some_and(|t| self.note_live(t))
    }

    pub(crate) fn live_for(&self, id: EntityId) -> bool {
        if let Some(t) = self.tabs.get(self.active).filter(|t| t.e.entity_id() == id) {
            return self.note_live(t);
        }
        if let Some(t) = self.link_source(id) {
            return self.note_live(t);
        }
        if let Some(pane) = self
            .split
            .iter()
            .chain(self.grid.branches.iter().map(|(_, p)| p))
            .find(|p| p.mirror.entity_id() == id)
        {
            return pane.live_override().unwrap_or(self.workspace.live);
        }
        self.visible_mirrors()
            .find(|l| l.editor().is_some_and(|e| e.entity_id() == id))
            .and_then(|l| self.link_source(l.source))
            .map_or(self.workspace.live, |t| self.note_live(t))
    }

    pub(crate) fn live_in_host(&self, host: bases::Host) -> bool {
        match host {
            bases::Host::Pane(p) => self.live_in_pane(p),
            bases::Host::Window(id) => self.live_for(id),
        }
    }

    pub(crate) fn live_in_pane(&self, pane: PaneTarget) -> bool {
        if let Some(link) = self.pane_link(pane) {
            return self.live_for(link.source);
        }
        if pane == PaneTarget::Active {
            return self.active_live();
        }
        pane.pane(self)
            .is_some_and(|p| p.live_override().unwrap_or(self.workspace.live))
    }

    // A regular split owns its projection even while a different group
    // owns the writable buffer. Keep its choice on the group's saved view.
    pub(crate) fn change_split_mode(
        &mut self,
        target: PaneTarget,
        path: &str,
        live: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let stale = "Split note changed or unavailable";
        let tab = self.tabs.iter().find(|t| t.n.path == path).ok_or(stale)?;
        if tab.opening
            || tab.conflict.is_some()
            || tab.e.read(cx).is_composing()
            || self.review.is_some()
            || self.move_progress.is_some()
        {
            return Err(stale);
        }
        let next = (live != self.workspace.live).then_some(live);
        if self.live_in_pane(target) != live && !self.guard_pane_base(target, cx) {
            return Err("Finish the embedded Base edit first");
        }
        let pane = target.pane_mut(self).ok_or(stale)?;
        if pane.state.selected != path
            || pane.file.is_some()
            || pane.state.empty_tabs.contains(&true)
            || pane.mirror.read(cx).is_composing()
            || pane.reader_find.as_ref().is_some_and(|q| q.composing(cx))
        {
            return Err(stale);
        }
        let view = pane
            .state
            .other
            .iter_mut()
            .find(|v| v.path == path)
            .ok_or(stale)?;
        if view.live_override != next {
            view.live_override = next;
            pane.mirror.update(cx, |_, cx| cx.notify());
            self.dismiss_hover(cx);
            cx.notify();
        }
        Ok(())
    }

    // A writer also supplies the projection for its linked read-only tabs.
    // Keep overrides with the editor through renames and window transfers.
    pub(crate) fn change_note_mode(
        &mut self,
        id: EntityId,
        live: bool,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let tab = self.link_source(id).ok_or("Заметка закрыта")?;
        let next = (live != self.workspace.live).then_some(live);
        if tab.live_override == next {
            return Ok(());
        }
        if self.note_live(tab) != live && self.pending_live_base(id) {
            return Err(self
                .appearance
                .language
                .text(
                    "Завершите или отмените правку встроенной базы перед сменой режима",
                    "Finish or cancel the embedded Base edit before changing mode",
                )
                .into());
        }
        if tab.opening
            || tab.conflict.is_some()
            || tab.e.read(cx).is_composing()
            || self
                .visible_mirrors()
                .any(|l| l.source == id && l.editor().is_some_and(|e| e.read(cx).is_composing()))
        {
            return Err(self
                .appearance
                .language
                .text(
                    "Завершите ввод и разрешите конфликт заметки",
                    "Finish input and resolve the note conflict",
                )
                .into());
        }
        let tab = self
            .tabs
            .iter_mut()
            .find(|t| t.e.entity_id() == id)
            .or_else(|| self.linked_sources.get_mut(&id))
            .ok_or("Заметка закрыта")?;
        tab.live_override = next;
        tab.e.update(cx, |_, cx| cx.notify());
        if !live
            && self
                .live_task_origin
                .as_ref()
                .is_some_and(|(owner, _)| *owner == id)
        {
            self.live_task_origin = None;
            self.task_trail = Default::default();
        }
        self.dismiss_hover(cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn live_views(&self) -> impl Iterator<Item = Surface<'_>> {
        let main = self
            .tabs
            .get(self.active)
            .filter(|_| !self.special_view() && self.graph.is_none())
            .map(|t| Surface {
                path: &t.n.path,
                e: &t.e,
                live: &t.live,
                reading: self.preview(),
                target: PaneTarget::Active,
            });
        let other = self
            .split
            .iter()
            .map(|p| (PaneTarget::Secondary, p))
            .chain(
                self.grid
                    .branches
                    .iter()
                    .map(|(_, p)| (PaneTarget::Branch(p.mirror.entity_id()), p)),
            )
            .filter(|(_, p)| {
                !p.state.selected.is_empty()
                    && p.file.is_none()
                    && !p.state.empty_tabs.contains(&true)
            })
            .map(|(target, p)| Surface {
                path: &p.state.selected,
                e: &p.mirror,
                live: &p.live,
                reading: p.state.reading,
                target,
            });
        main.into_iter().chain(other)
    }

    // A detached editor still has a linked reader in the main window. Give its
    // projection exactly one owner, and never route pane controls through it.
    pub(super) fn media_views(
        &self,
    ) -> impl Iterator<Item = (Option<AnyWindowHandle>, Surface<'_>)> {
        let panes = self
            .live_views()
            .filter(|v| {
                v.target != PaneTarget::Active
                    || self
                        .tabs
                        .get(self.active)
                        .is_some_and(|t| t.popout.is_none())
            })
            .map(|view| (None, view));
        let windows = self.popouts.iter().filter_map(|&h| {
            if self.window_slides.contains_key(&h.window_id())
                || self
                    .window_blanks
                    .get(&h.window_id())
                    .is_some_and(|b| b.contains(&true))
            {
                return None;
            }
            let t = self.window_tab(h)?;
            let mut view = t.surface();
            view.reading = self.pdf.windows.contains_key(&h.window_id());
            Some((Some(h), view))
        });
        panes.chain(windows)
    }

    pub(super) fn card_events(
        &self,
        body: Stateful<Div>,
        id: EntityId,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        body.on_hover(cx.listener(move |s, over: &bool, _, cx| {
            if !*over {
                s.hover_list(id, None, cx);
            }
        }))
        .capture_key_down(cx.listener(move |s, ev: &KeyDownEvent, w, cx| {
            if let Some(key) = live_table::cell_key(ev)
                && s.live_for(id)
                && s.live_views()
                    .any(|view| view.e.entity_id() == id && view.move_table_selection(key, w, cx))
            {
                return;
            }
            if CardCommand::shortcut(ev)
                && s.live_views()
                    .any(|view| view.e.entity_id() == id && view.keyboard_card_menu(s, ev, w, cx))
            {
                cx.stop_propagation();
                w.prevent_default();
            }
        }))
        .on_action(cx.listener(move |s, command: &CardCommand, w, cx| {
            let selected = s
                .live_views()
                .find(|v| v.e.entity_id() == id)
                .and_then(|v| v.card_command(s, command, cx));
            if let Some((page, action)) = selected {
                s.activate_card(id, page, action, w, cx);
            } else {
                s.status = "Команда недоступна. Откройте меню вложения заново".into();
                cx.notify();
            }
        }))
        .capture_any_mouse_down(cx.listener(move |s, ev: &MouseDownEvent, w, cx| {
            if s.live_views().any(|t| {
                !t.reading
                    && t.e.entity_id() == id
                    && (t.card_menu(s, ev, w, cx)
                        || (s.live_for(id) && t.press_media(&s.v, ev, cx))
                        || (!t.e.read(cx).is_composing() && t.live.1.press_picture(ev))
                        || t.press_block(ev, cx)
                        || t.press_fold(ev, cx)
                        || t.live.1.cards.press(ev))
            }) {
                cx.stop_propagation();
                w.prevent_default();
            }
        }))
        .capture_any_mouse_up(cx.listener(move |s, ev: &MouseUpEvent, w, cx| {
            let media_press = s
                .live_views()
                .find(|t| !t.reading && t.e.entity_id() == id)
                .and_then(|t| t.release_media(ev, cx).map(|press| (t.target, press)));
            if let Some((pane, press)) = media_press {
                cx.stop_propagation();
                w.prevent_default();
                s.activate_media(pane, press, w, cx);
                return;
            }
            let picture = s
                .live_views()
                .find(|t| !t.reading && t.e.entity_id() == id)
                .and_then(|t| {
                    let path = t.live.1.release_image(ev)?;
                    let e = t.e.read(cx);
                    (!e.is_composing()
                        && t.live
                            .0
                            .borrow()
                            .as_ref()
                            .is_some_and(|p| ropes_are_instances(e.text(), &p.source)))
                    .then(|| (path, t.target, t.path.to_owned()))
                });
            if let Some(((path, link), other, source)) = picture {
                cx.stop_propagation();
                w.prevent_default();
                if s.live_for(id) && s.zoom.is_none() && s.pictures.board_image(&path).is_some() {
                    if let Some(cmd) = link {
                        if (other == PaneTarget::Active || other.focus(s, w, cx))
                            && s.tabs.get(s.active).is_some_and(|t| {
                                t.n.path == source && !t.opening && t.conflict.is_none()
                            })
                        {
                            s.action(cmd, w, cx);
                        }
                    } else if s.v.is_board(&path) {
                        if s.workspace.canvas && s.workspace.page_preview {
                            let _ = s.preview_visit(
                                vault::PreviewTarget::File(path, None),
                                None,
                                w,
                                cx,
                            );
                        }
                    } else {
                        s.show_note_picture(path, other, w, cx);
                    }
                }
                return;
            }
            if s.live_views().any(|t| {
                !t.reading
                    && t.e.entity_id() == id
                    && (t.release_block(ev, w, cx)
                        || t.release_fold(ev, s.workspace.properties, cx))
            }) {
                cx.stop_propagation();
                w.prevent_default();
                return;
            }
            let hit = s
                .live_views()
                .find(|t| !t.reading && t.e.entity_id() == id)
                .and_then(|t| t.live.1.cards.release(ev));
            if let Some((page, action)) = hit {
                cx.stop_propagation();
                w.prevent_default();
                s.activate_card(id, page, action, w, cx);
            }
        }))
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn fold_card_block(
        &self,
        id: EntityId,
        window: Option<AnyWindowHandle>,
        page: &Arc<vault::LiveNotes>,
        index: usize,
        row: usize,
        collapsed: bool,
        nested: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let view = self
            .media_views()
            .find_map(|(owner, v)| {
                (owner == window && !v.reading && v.e.entity_id() == id).then_some(v)
            })
            .ok_or("Focus the note first")?;
        let card = page.cards.get(index).ok_or("Card unavailable")?;
        let mut data = view.live.0.borrow_mut();
        let e = view.e.read(cx);
        let s = data
            .as_mut()
            .filter(|s| {
                self.live_for(view.e.entity_id())
                    && !s.media.rebuild
                    && !e.is_composing()
                    && ropes_are_instances(&s.source, e.text())
                    && s.media.notes.as_ref().is_some_and(|p| Arc::ptr_eq(p, page))
                    && s.card_visible(card)
                    && card.row_page(row) == Some(s.media.card_page(card))
            })
            .ok_or("Card changed. Refresh desktop_note_cards")?;
        let before = card
            .collapsed(row)
            .ok_or("Choose a foldable block or callout")?;
        if before != collapsed || nested {
            let next = page
                .fold_block(index, row, collapsed, nested)
                .ok_or("Block unavailable")?;
            s.media.set_notes(Arc::new(next));
            drop(data);
            cx.notify();
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn turn_card_page(
        &self,
        id: EntityId,
        window: Option<AnyWindowHandle>,
        page: &Arc<vault::LiveNotes>,
        index: usize,
        from: usize,
        to: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let view = self
            .media_views()
            .find_map(|(owner, v)| {
                (owner == window && !v.reading && v.e.entity_id() == id).then_some(v)
            })
            .ok_or("Focus the note first")?;
        let card = page.cards.get(index).ok_or("Card unavailable")?;
        if !self.live_for(view.e.entity_id())
            || to >= card.page_count()
            || view.e.read(cx).is_composing()
        {
            return Err("Card page unavailable");
        }
        {
            let mut data = view.live.0.borrow_mut();
            let s = data
                .as_mut()
                .filter(|s| {
                    ropes_are_instances(&s.source, view.e.read(cx).text())
                        && s.media.notes.as_ref().is_some_and(|n| Arc::ptr_eq(page, n))
                        && s.card_visible(card)
                        && s.media.card_page(card) == from
                })
                .ok_or("Card changed. Refresh desktop_note_cards")?;
            s.media.card_pages.insert(card.range.start, to);
        }
        // Keep the new first row in sight when the footer was used.
        video::reveal_embed(card.range.start, view.e, cx);
        cx.notify();
        Ok(())
    }

    fn activate_card(
        &mut self,
        view_id: EntityId,
        page: Arc<vault::LiveNotes>,
        action: live_cards::Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.live_for(view_id)
            || self.review.is_some()
            || self.move_progress.is_some()
            || self.graph.is_some()
        {
            return;
        }
        if let live_cards::Action::Fold {
            card,
            row,
            collapsed,
            nested,
        } = &action
        {
            let _ =
                self.fold_card_block(view_id, None, &page, *card, *row, *collapsed, *nested, cx);
            return;
        }
        // Paging only changes this surface. Do not move focus to a mirrored editor.
        if let live_cards::Action::Page { card, from, to } = &action {
            let _ = self.turn_card_page(view_id, None, &page, *card, *from, *to, cx);
            return;
        }
        let Some(view) = self
            .live_views()
            .find(|v| !v.reading && v.e.entity_id() == view_id)
        else {
            return;
        };
        let Some(t) = self.tabs.iter().find(|t| t.n.path == view.path) else {
            return;
        };
        let e = view.e.read(cx);
        if e.is_composing()
            || t.e.read(cx).is_composing()
            || (view.target != PaneTarget::Active && e.value() != t.e.read(cx).value())
        {
            return;
        }

        let mark = {
            let snapshot = view.live.0.borrow();
            let Some(s) = snapshot.as_ref().filter(|s| {
                ropes_are_instances(e.text(), &s.source)
                    && s.media
                        .notes
                        .as_ref()
                        .is_some_and(|n| Arc::ptr_eq(n, &page))
            }) else {
                return;
            };
            if let live_cards::Action::Task(task) = &action
                && task.path == view.path
            {
                let Some(at) = s.spans.iter().find_map(|(r, style)| {
                    (matches!(style,LiveStyle::Task(done) if *done==task.done)
                        && s.source.byte_to_line_idx(r.start, LineType::LF) == task.row as usize)
                        .then_some(r.start + 1)
                }) else {
                    return;
                };
                Some(at)
            } else {
                None
            }
        };
        if t.conflict.is_some() || self.v.changed(&t.n.path, &t.n.rev) {
            self.status = "Заметка изменилась. Проверьте источник вставки".into();
            cx.notify();
            return;
        }
        if let live_cards::Action::Link(from, _, _) = &action
            && !self.current_link_origin(view.path, from, &page.sources, cx)
        {
            self.status = "Источник ссылки изменился. Обновите просмотр".into();
            cx.notify();
            return;
        }
        let id = t.e.entity_id();
        // Only the canonical editor owns writes. The mirror may have a different selection.
        if view.target != PaneTarget::Active
            && (!view.target.focus(self, w, cx)
                || self.preview()
                || self
                    .tabs
                    .get(self.active)
                    .is_none_or(|t| t.e.entity_id() != id)
                || self
                    .split
                    .as_ref()
                    .is_none_or(|p| p.mirror.entity_id() == view_id))
        {
            return;
        }
        self.focus_document(w, cx);
        if let Some(at) = mark {
            if let Err(err) = self.toggle_live(id, at, w, cx) {
                self.status = err;
                cx.notify();
            }
        } else {
            let cmd = match action {
                live_cards::Action::Page { .. } | live_cards::Action::Fold { .. } => return,
                live_cards::Action::Picture(path) => {
                    if self.v.is_board(&path) {
                        if self.workspace.canvas && self.workspace.page_preview {
                            let _ = self.preview_visit(
                                vault::PreviewTarget::File(path, None),
                                None,
                                w,
                                cx,
                            );
                        }
                    } else {
                        self.show_picture(Some(path), w, cx);
                    }
                    return;
                }
                live_cards::Action::Marker(marker, toggle) => {
                    if let Err(message) = self.activate_card_marker(&page, &marker, toggle, w, cx) {
                        self.status = message;
                        cx.notify();
                    }
                    return;
                }
                live_cards::Action::Task(task) => {
                    self.change_task_from_card(task, &page, w, cx);
                    return;
                }
                live_cards::Action::Link(from, target, m) => {
                    Cmd::clicked_link(from, target, m, false)
                }
            };
            self.action(cmd, w, cx);
        }
    }
    pub(crate) fn activate_card_marker(
        &mut self,
        page: &vault::LiveNotes,
        marker: &crate::live_cards::Target,
        toggle: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let t = self.tabs.get(self.active).ok_or("Заметка закрыта")?;
        if !self.current_link_origin(&t.n.path, &marker.origin.path, &page.sources, cx) {
            return Err("Источник вставки изменился".into());
        }
        match &marker.kind {
            crate::live_cards::Destination::Tag(tag) => self.select_tag(tag, toggle, w, cx),
            crate::live_cards::Destination::Source(row, action) => {
                self.card_source_action(
                    reading::source::Location::Pane(PaneTarget::Active),
                    &marker.origin,
                    *row,
                    marker.table.as_ref(),
                    marker.code.as_deref(),
                    *action,
                    w,
                    cx,
                )?;
            }
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn live_task_key(&self, redo: bool, w: &Window, cx: &App) -> bool {
        if !self.active_live() || self.graph.is_some() || self.special_view() || self.preview() {
            return false;
        }
        let Some((id, source)) = &self.live_task_origin else {
            return false;
        };
        let Some(t) = self
            .tabs
            .get(self.active)
            .filter(|t| t.e.entity_id() == *id)
        else {
            return false;
        };
        let e = t.e.read(cx);
        !e.is_composing()
            && e.focus_handle(cx).is_focused(w)
            && ropes_are_instances(e.text(), source)
            && self.task_trail.next(*id, redo).is_some()
    }
    pub(super) fn invalidate_live_source(&self, path: &str) {
        self.invalidate_live_sources(std::iter::once(path));
    }

    pub(super) fn invalidate_live_sources<'a>(&self, paths: impl Iterator<Item = &'a str> + Clone) {
        for view in self.card_sources() {
            let mut current = view.live.0.borrow_mut();
            let Some(snapshot) = current.as_mut() else {
                continue;
            };
            let media = &mut snapshot.media;
            if paths.clone().any(|path| {
                view.path != path
                    && (media.checking
                        || media
                            .notes
                            .as_ref()
                            .is_some_and(|notes| notes.sources.contains(path)))
            }) {
                // Keep the last painted card until the new snapshot is ready.
                if media.checking {
                    Arc::make_mut(&mut media.embeds);
                }
                media.checking = false;
                media.rebuild = true;
            }
        }
    }
    pub(super) fn poll_live_notes(&self, refresh: bool, cx: &mut Context<Self>) {
        for view in self
            .card_sources()
            .filter(|v| self.live_for(v.e.entity_id()))
        {
            self.poll_surface(view, refresh, cx);
        }
    }
    fn poll_surface(&self, t: Surface<'_>, refresh: bool, cx: &mut Context<Self>) {
        let mut current = t.live.0.borrow_mut();
        let Some(snapshot) = current.as_mut() else {
            return;
        };
        let media = &mut snapshot.media;
        let strict = self.workspace.strict_line_breaks;
        let folding = self.workspace.folding();
        if media.checking
            || media.embeds.is_empty()
            || (!media.rebuild
                && media.notes.as_ref().is_some_and(|n| {
                    n.sources.strict_line_breaks == strict
                        && n.sources.folding == folding
                        && (!refresh || n.sources.is_empty())
                }))
        {
            return;
        }
        media.checking = true;
        media.rebuild = false;
        let buffers = self.page_buffers(t.path, cx);
        let old = media.notes.clone();
        let generation = media.notes_generation;
        let embeds = media.embeds.clone();
        let source = snapshot.source.clone();
        let from = t.path.to_owned();
        let v = self.v.clone();
        let index = Rc::downgrade(&t.live.0);
        cx.spawn(async move |this, cx| {
            let vault = v.clone();
            let path = from.clone();
            let input = embeds.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    if old.as_ref().is_some_and(|n| {
                        n.sources.strict_line_breaks == strict
                            && n.sources.folding == folding
                            && !n.sources.changed_with_buffers(&vault, &buffers)
                    }) {
                        return None;
                    }
                    let mut notes =
                        vault.live_notes_with_buffers(&path, source.to_string(), &input, &buffers);
                    if let Some(previous) = old.as_ref() {
                        notes.restore_folds(previous);
                    }
                    syntax::prepare(notes.cards.iter().flat_map(|card| card.code_blocks()));
                    Some(Arc::new(notes))
                })
                .await;
            let _ = this.update(cx, |desk, cx| {
                let Some(index) = index.upgrade() else { return };
                let mut current = index.borrow_mut();
                let Some(s) = current
                    .as_mut()
                    .filter(|s| Arc::ptr_eq(&s.media.embeds, &embeds))
                else {
                    return;
                };
                s.media.checking = false;
                if strict != desk.workspace.strict_line_breaks
                    || folding != desk.workspace.folding()
                {
                    s.media.rebuild = true;
                    cx.notify();
                    return;
                }
                if let Some(notes) = result
                    && Arc::ptr_eq(&v, &desk.v)
                    && desk
                        .card_sources()
                        .any(|t| t.path == from && Rc::ptr_eq(&index, &t.live.0))
                {
                    if s.media.notes_generation == generation {
                        s.media.set_notes(notes);
                    } else {
                        // A fold changed during the background read. Rebase on the
                        // current view on the next poll instead of reverting it.
                        s.media.rebuild = true;
                    }
                }
                cx.notify();
            });
        })
        .detach()
    }
    fn layout_note_blocks(
        &self,
        s: &Snapshot,
        active: &[Range<usize>],
        host: bases::Host,
        bases: &mut Vec<(usize, WeakEntity<Desk>, bases::Host)>,
        blocks: &mut Vec<live_media::Block>,
        cx: &Context<Self>,
    ) {
        let mut add = |first, last, header: &Range<usize>, range: &Range<usize>| {
            if active
                .iter()
                .any(|a| a.start < range.end && range.start < a.end)
            {
                return;
            }
            bases.push((first, cx.weak_entity(), host));
            blocks.push(live_media::Block {
                header: header.clone(),
                first,
                last,
                edit: header.start,
            });
        };
        if self.workspace.bases {
            for d in &s.media.bases {
                add(d.first, d.last, &d.header, &d.range);
            }
        }
        if self.workspace.search_enabled {
            for d in s
                .media
                .queries
                .iter()
                .take(vault::bases::LiveQuery::MAX_BLOCKS)
            {
                add(d.first, d.last, &d.header, &d.range);
            }
        }
    }

    fn layout_visuals(
        &self,
        s: &Snapshot,
        active: &[Range<usize>],
        blocks: &mut Vec<live_media::Block>,
        inline: &mut Vec<live_media::InlineImage>,
        tiles: &mut Vec<live_media::Tile>,
    ) {
        for f in &s.media.figures {
            if !active
                .iter()
                .any(|a| a.start < f.range.end && f.range.start < a.end)
                && let Some(mut tile) = self.figures.tile(&f.figure, f.last)
            {
                if f.figure.kind == vault::FigureKind::Inline
                    && tile.width <= 240.
                    && tile.height <= 40.
                    && s.tables
                        .binary_search_by_key(&f.first, |row| row.row)
                        .ok()
                        .is_none_or(|i| s.tables[i].contains_span(&f.range))
                    && s.parts
                        .get(s.parts.partition_point(|(r, _)| r.end <= f.range.start))
                        .is_none_or(|(r, _)| r.start >= f.range.end)
                {
                    inline.push(live_media::InlineImage::fit_inline(f.range.clone(), tile));
                } else {
                    if let Some(header) = &f.header
                        && s.parts
                            .get(s.parts.partition_point(|(r, _)| r.end <= header.start))
                            .is_none_or(|(r, _)| r.start >= header.end)
                    {
                        tile.line = f.first;
                        let edit = if f.first == f.last {
                            f.range.start + 2
                        } else {
                            header.end + 1
                        };
                        blocks.push(live_media::Block {
                            header: header.clone(),
                            first: f.first,
                            last: f.last,
                            edit,
                        });
                    }
                    tiles.push(tile)
                }
            }
        }
        for (line, r, p) in &s.media.pictures {
            if (self.workspace.canvas || !self.v.is_board(&p.path))
                && !active.iter().any(|a| a.start < r.end && r.start < a.end)
                && let Some(tile) = live_media::Tile::new(*line, p, &self.pictures)
            {
                if s.media.standalone.contains(&r.start) {
                    blocks.push(live_media::Block {
                        header: r.clone(),
                        first: *line,
                        last: *line,
                        edit: r.start,
                    });
                } else if s.can_replace_picture(r) {
                    if s.tables.binary_search_by_key(line, |row| row.row).is_ok() {
                        inline.push(live_media::InlineImage::fit_box(
                            r.clone(),
                            tile,
                            160.,
                            240.,
                        ));
                        continue;
                    }
                    if self.v.is_board(&p.path) || (tile.width <= 240. && tile.height <= 240.) {
                        inline.push(live_media::InlineImage::fit_box(
                            r.clone(),
                            tile,
                            240.,
                            240.,
                        ));
                        continue;
                    }
                }
                tiles.push(tile);
            }
        }
    }

    pub(super) fn sync_live_media(&self, cx: &mut Context<Self>) {
        self.poll_live_notes(false, cx);
        // File creation and deletion can change styles without changing text.
        // Refresh each visible editor once per index, including source mode.
        if colors::styles_missing(self.appearance.light) {
            let index = Arc::downgrade(&self.v);
            for t in self.card_sources() {
                let changed = t.live.0.borrow_mut().as_mut().is_some_and(|snapshot| {
                    if snapshot.link_index.ptr_eq(&index) {
                        return false;
                    }
                    snapshot.link_index = index.clone();
                    true
                });
                if changed {
                    t.e.update(cx, |_, cx| cx.notify());
                }
            }
        }
        for (host, link) in self.mirror_hosts() {
            link.sync_visuals(self, host, cx);
            if let Some(cards) = link.cards() {
                if self.sync_player_slots(&cards.media, host, cx) {
                    cards
                        .editor
                        .update(cx, |field, cx| field.refresh_spacers(cx));
                }
                cards.sync(self, link, cx);
            }
        }
        for (child, t) in self.media_views() {
            let mut blocks = vec![];
            let mut inline = vec![];
            let mut tiles = vec![];
            let mut cards = vec![];
            let mut bases = vec![];
            if self.live_for(t.e.entity_id())
                && !t.reading
                && let Some(s) = t.live.0.borrow().as_ref()
            {
                if ropes_are_instances(&s.source, t.e.read(cx).text())
                    && !t.e.read(cx).is_composing()
                {
                    let host = if child.is_some() {
                        bases::Host::Window(t.e.entity_id())
                    } else {
                        bases::Host::Pane(t.target)
                    };
                    self.layout_note_blocks(s, &s.active, host, &mut bases, &mut blocks, cx);
                }
                if let Some(notes) = &s.media.notes {
                    for (i, c) in notes.cards.iter().enumerate() {
                        if s.card_visible(c) {
                            cards.push((notes.clone(), i, s.media.card_page(c)));
                        }
                    }
                }
                self.layout_visuals(s, &s.active, &mut blocks, &mut inline, &mut tiles);
            }
            blocks.sort_by_key(|b| b.header.start);
            inline.sort_by_key(|i| i.range.start);
            let changed = t.live.1.replace_blocks(blocks) | t.live.1.replace_inline(inline);
            t.live.1.bases.replace(bases);
            if changed {
                let blocks = t.live.1.blocks.borrow();
                let ranges = t
                    .live
                    .0
                    .borrow()
                    .as_ref()
                    .filter(|s| ropes_are_instances(&s.source, t.e.read(cx).text()))
                    .map(|s| s.preview_ranges(&t.live.1))
                    .unwrap_or_default();
                let widths = t
                    .live
                    .1
                    .inline
                    .borrow()
                    .iter()
                    .map(|i| (i.range.clone(), i.advance))
                    .chain(blocks.iter().map(|b| (b.header.clone(), px(4.))))
                    .collect();
                t.e.update(cx, |e, cx| {
                    if let Some(s) = t
                        .live
                        .0
                        .borrow()
                        .as_ref()
                        .filter(|s| ropes_are_instances(&s.source, e.text()))
                    {
                        let elements = s.elements(&t.live.1);
                        s.update_rules(&t.live.1, &elements, self.appearance.light);
                        s.install_elements(
                            &t.live.1,
                            elements,
                            &s.window,
                            s.projected.then_some(&s.active),
                            self.appearance.light,
                            self.appearance.note_font(),
                            e,
                            cx,
                        );
                    }
                    e.refresh_spacers(cx);
                    e.set_preview_blocks(ranges, cx);
                    e.set_projected_widths(widths, cx);
                });
            }
            let footer = if t.reading || child.is_some() {
                None
            } else {
                self.document_owner(t.path).and_then(|id| {
                    let height = self
                        .tabs
                        .iter()
                        .find(|tab| tab.e.entity_id() == id)?
                        .footer
                        .as_ref()?
                        .footer_height;
                    let map = t.e.read(cx).display_map();
                    let last = map.buffer_line_count().saturating_sub(1);
                    let row = map.display_row_to_buffer_line(map.buffer_line_to_display_row(last));
                    Some((row, cx.entity().downgrade(), id, height))
                })
            };
            let key = |(row, _, owner, height): &(usize, WeakEntity<Desk>, EntityId, u16)| {
                (*row, *owner, *height)
            };
            let footer_changed =
                t.live.1.footer.borrow().as_ref().map(key) != footer.as_ref().map(key);
            t.live.1.footer.replace(footer);
            let host = child.map_or(
                live_media::PlayerHost::Pane(t.target),
                live_media::PlayerHost::Window,
            );
            let player_changed = self.sync_player_slots(&t.live.1, host, cx);
            tiles.sort_by_key(|t| t.line);
            if footer_changed
                | player_changed
                | t.live.1.replace(tiles)
                | t.live.1.cards.replace(
                    cards,
                    &self.v,
                    self.appearance.light,
                    self.workspace.show_indent_guides(),
                    &self.figures,
                    &self.pictures,
                )
            {
                t.e.update(cx, |e, cx| e.refresh_spacers(cx));
            }
        }
    }
}
type Spans = Vec<(Range<usize>, LiveStyle)>;

// Do not retain obsolete vault indexes just for a render cache key.
#[derive(Clone)]
struct LinkContext {
    index: std::sync::Weak<Vault>,
    path: String,
}

impl PartialEq for LinkContext {
    fn eq(&self, other: &Self) -> bool {
        self.index.ptr_eq(&other.index) && self.path == other.path
    }
}

impl LinkContext {
    fn new(index: &Arc<Vault>, path: &str, light: bool) -> Option<Self> {
        colors::styles_missing(light).then(|| Self {
            index: Arc::downgrade(index),
            path: path.to_owned(),
        })
    }

    fn for_editor(d: &Desk, id: EntityId) -> Option<Self> {
        let path = d.link_source(id).map(|t| t.n.path.as_str()).or_else(|| {
            d.split
                .iter()
                .chain(d.grid.branches.iter().map(|(_, p)| p))
                .find(|pane| pane.mirror.entity_id() == id)
                .map(|pane| pane.state.selected.as_str())
        })?;
        Self::new(&d.v, path, d.appearance.light)
    }
}

#[cfg(test)]
fn decorate(
    spans: &Spans,
    window: &Range<usize>,
    active: &[Range<usize>],
    light: bool,
    em: f32,
) -> Vec<TextDecoration> {
    markdown_styles(spans, window, Some(active), light, em, None)
}

fn markdown_styles(
    spans: &Spans,
    window: &Range<usize>,
    preview: Option<&[Range<usize>]>,
    light: bool,
    em: f32,
    links: Option<&LinkContext>,
) -> Vec<TextDecoration> {
    let vault = links.and_then(|ctx| ctx.index.upgrade());
    let source = vault.as_deref().zip(links.map(|ctx| ctx.path.as_str()));
    let theme = colors::tasks(light);
    // Spans are ordered by source position. Keep the enclosing block's
    // weight while processing inline runs, including clipped viewport rows.
    let mut parent_weight = (0, FontWeight(theme.body_weight()));
    spans
        .iter()
        .take_while(|(r, _)| r.start < window.end)
        .filter_map(|(r, kind)| {
            if r.end <= window.start {
                return None;
            }
            // Source views never replace Markdown with interactive controls.
            if preview.is_none()
                && matches!(
                    kind,
                    LiveStyle::Callout { .. }
                        | LiveStyle::Bullet(_)
                        | LiveStyle::OrderedMarker
                        | LiveStyle::TableRule(_)
                        | LiveStyle::TableHeader
                        | LiveStyle::Task(_)
                        | LiveStyle::Footnote { .. }
                )
            {
                return None;
            }
            let heading_marker = if matches!(kind, LiveStyle::HeadingMarker) {
                colors::get(light, "--heading-formatting")
            } else {
                None
            };
            let active_syntax = !matches!(
                kind,
                LiveStyle::Task(_)
                    | LiveStyle::Link(_)
                    | LiveStyle::Tag(_)
                    | LiveStyle::Comment
                    | LiveStyle::Heading(_)
                    | LiveStyle::Inline(_)
            ) && preview
                .is_some_and(|active| active.iter().any(|a| a.start < r.end && r.start < a.end));
            if active_syntax && heading_marker.is_none() {
                return None;
            }
            let mut style = HighlightStyle::default();
            let mut underline_pattern = None;
            match kind {
                LiveStyle::Tag(_) => {
                    let color = colors::color(
                        light,
                        "--tag-color",
                        rgb(if light { 0x6034a0 } else { 0xc4a7ff }),
                    );
                    style.color = Some(color.into());
                    style.background_color = Some(
                        colors::color(light, "--tag-background", Rgba { a: 0.14, ..color }).into(),
                    );
                }
                LiveStyle::Link(target) => {
                    (style, underline_pattern) = colors::link_style(
                        light,
                        target,
                        source,
                        rgb(if light { 0x6034a0 } else { 0xc4a7ff }),
                        false,
                        true,
                        em,
                    );
                }
                LiveStyle::Footnote { .. } => {
                    style.font_weight = Some(FontWeight::SEMIBOLD);
                    style.color = Some(rgb(if light { 0x6034a0 } else { 0xc4a7ff }).into());
                }
                LiveStyle::Task(done) => {
                    if preview.is_some_and(|active| {
                        !active.iter().any(|a| a.start < r.end && r.start < a.end)
                    }) {
                        return None;
                    }
                    style.font_weight = Some(FontWeight::BOLD);
                    style.background_color = Some(
                        rgb(match (light, done) {
                            (true, true) => 0xcceedd,
                            (true, false) => 0xeae5fa,
                            (false, true) => 0x225341,
                            (false, false) => 0x473b60,
                        })
                        .into(),
                    );
                }
                LiveStyle::Callout {
                    kind, identifier, ..
                } => {
                    let color = reading::callout_color(kind, identifier, light);
                    style.color = Some(color.into());
                    style.font_weight = Some(FontWeight(theme.semibold_weight()));
                }
                LiveStyle::HorizontalRule | LiveStyle::SetextUnderline { .. } => return None,
                LiveStyle::TableRule(_) => {
                    style.color = Some(rgb(if light { 0x75688a } else { 0x9888ae }).into())
                }
                LiveStyle::Comment => {
                    style.color = Some(rgb(if light { 0x707078 } else { 0x9996a3 }).into())
                }
                LiveStyle::Marker | LiveStyle::HeadingMarker
                    if preview.is_some() && !active_syntax =>
                {
                    style.fade_out = Some(1.0);
                }
                LiveStyle::Bullet(_) | LiveStyle::OrderedMarker => {
                    style.color = Some(colors::list_marker(light, false).into());
                }
                LiveStyle::Marker | LiveStyle::HeadingMarker => {
                    let muted = rgb(if light { 0x707078 } else { 0x9996a3 });
                    style.color = Some(
                        heading_marker
                            .unwrap_or_else(|| colors::color(light, "--text-muted", muted))
                            .into(),
                    );
                }
                LiveStyle::Heading(level) => {
                    style.font_weight = Some(
                        theme
                            .heading_weight(*level)
                            .map(FontWeight)
                            .unwrap_or_else(|| FontWeight(theme.semibold_weight())),
                    );
                    style.font_style = theme.heading_italic(*level).map(|italic| {
                        if italic {
                            FontStyle::Italic
                        } else {
                            FontStyle::Normal
                        }
                    });
                    style.color = Some(
                        colors::heading(
                            light,
                            *level,
                            rgb(if light { 0x6541ad } else { 0xb59af5 }),
                        )
                        .into(),
                    );
                }
                LiveStyle::TableHeader => {
                    style.font_weight = Some(FontWeight(theme.semibold_weight()));
                    style.color = Some(
                        colors::color(
                            light,
                            "--table-header-color",
                            colors::color(
                                light,
                                "--table-text-color",
                                rgb(if light { 0x6541ad } else { 0xb59af5 }),
                            ),
                        )
                        .into(),
                    );
                }
                LiveStyle::Inline(f) => {
                    let weight = if parent_weight.0 >= r.end {
                        parent_weight.1
                    } else {
                        FontWeight(theme.body_weight())
                    };
                    style = reading::format_with_weight(*f, light, weight);
                    if *f == Format::Code && colors::get(light, "--code-background").is_none() {
                        style.background_color =
                            Some(rgb(if light { 0xeae5fa } else { 0x413755 }).into());
                    }
                }
            }
            if matches!(
                kind,
                LiveStyle::Heading(_) | LiveStyle::TableHeader | LiveStyle::Callout { .. }
            ) && let Some(weight) = style.font_weight
            {
                parent_weight = (r.end, weight);
            }
            let mut decoration =
                TextDecoration::new(r.start.max(window.start)..r.end.min(window.end), style);
            decoration.underline_pattern = underline_pattern;
            if matches!(kind, LiveStyle::Inline(Format::Code)) {
                decoration.font_family = Some(crate::fonts::mono().into());
                decoration.font_fallbacks = Some(crate::fonts::Family::Code.fallbacks());
            }
            if let LiveStyle::Heading(level) = kind {
                if let Some((name, fallbacks)) = crate::fonts::heading(*level) {
                    decoration.font_family = Some(name.into());
                    decoration.font_fallbacks = Some(fallbacks);
                }
                decoration.line_scale = Some(reading::lists::editor_scale(theme, *level, em));
            }
            Some(decoration)
        })
        .collect()
}

// Restrict font and projection metrics to nearby complete buffer lines.
// The Markdown model, targets and folds still cover the entire note.
fn live_window(text: &Rope, visible: Option<Range<usize>>, old: &Range<usize>) -> Range<usize> {
    if text.len() < 512 * 1024 {
        return 0..text.len();
    }
    nearby_lines(text, visible, old)
}

fn nearby_lines(text: &Rope, visible: Option<Range<usize>>, old: &Range<usize>) -> Range<usize> {
    let rows = text.byte_to_line_idx(text.len(), LineType::LF) + 1;
    let visible = visible.unwrap_or(0..1);
    let start = visible.start.min(rows - 1);
    let end = visible.end.clamp(start + 1, rows);
    let byte = |row| text.line_to_byte_idx(row, LineType::LF);
    if !old.is_empty() && old.start <= byte(start) && byte(end) <= old.end {
        return old.clone();
    }
    byte(start.saturating_sub(64))..byte((end + 64).min(rows))
}

fn lines(text: &Rope, r: Range<usize>) -> Range<usize> {
    let start = text.line_to_byte_idx(text.byte_to_line_idx(r.start, LineType::LF), LineType::LF);
    let end = text.line_to_byte_idx(text.byte_to_line_idx(r.end, LineType::LF) + 1, LineType::LF);
    start..end
}

// Full-buffer work can outlive a keystroke. Delay launching it until a
// short pause on larger notes. Replacing the owning Task cancels the timer.
pub(super) fn analysis_delay(bytes: usize) -> Option<std::time::Duration> {
    (bytes >= 64 * 1024).then(|| std::time::Duration::from_millis(100))
}
// A one-column header may not contain a pipe itself. Its delimiter
// must contain one. Bound preflight work while projection is pending.
fn possible_table_cell(text: &Rope, at: usize) -> bool {
    let row = text.byte_to_line_idx(at, LineType::LF);
    let start = text.line_to_byte_idx(row, LineType::LF);
    let tail = text.slice(start..);
    let mut chars = tail.chars();
    for _ in 0..2 {
        if chars
            .by_ref()
            .take_while(|&c| c != '\n')
            .take(8193)
            .any(|c| c == '|')
        {
            return true;
        }
    }
    false
}

pub(super) fn attach(editor: &Entity<EditorState>, enabled: bool, cx: &mut Context<Desk>) -> Index {
    crate::spelling::attach(editor, cx);
    let index = Index(
        Rc::new(RefCell::new(None)),
        Rc::default(),
        Rc::default(),
        RefCell::default(),
        Rc::default(),
    );
    let projection = index.0.clone();
    let media = index.1.clone();
    let live_input = Rc::new(std::cell::Cell::new(enabled));
    let input_enabled = live_input.clone();
    let layer = editor.update(cx, |state, cx| {
        let document = Rc::downgrade(&index.0);
        state.set_fold_click(move |editor, row, nested, cx| {
            let Some(document) = document.upgrade() else {
                return;
            };
            let data = document.borrow();
            let yaml = data
                .as_ref()
                .filter(|s| ropes_are_instances(editor.text(), &s.source))
                .and_then(Snapshot::yaml_end);
            let close = !editor.display_map().is_folded_at(row);
            crate::folding::set_current(editor, row, close, nested, yaml, cx);
        });
        let selection_source = Rc::downgrade(&index.0);
        state.set_selection_fragments(move |text, selected, visible| {
            let model = selection_source.upgrade()?;
            let snapshot = model.try_borrow().ok()?;
            let current = snapshot
                .as_ref()
                .filter(|s| s.projected && ropes_are_instances(text, &s.source))?;
            grips::highlight(text, &current.tables, &selected, visible)
        });
        let pipe_live = live_input.clone();
        let tables = Rc::downgrade(&index.0);
        state.set_pipe_input(move |text, edits| {
            if !pipe_live.get() {
                return true;
            }
            let cached = tables.upgrade().and_then(|document| {
                document
                    .borrow()
                    .as_ref()
                    .filter(|s| s.projected && ropes_are_instances(&s.source, text))
                    .map(|s| s.tables.clone())
            });
            if let Some(rows) = cached {
                return live_table::typed_pipes(text, &rows, edits);
            }
            if !edits
                .iter()
                .any(|(r, _)| !r.is_empty() || possible_table_cell(text, r.start))
            {
                return true;
            }
            let rows = vault::markdown_rows(&text.to_string());
            live_table::typed_pipes(text, &rows, edits)
        });
        let typing_source = Rc::downgrade(&index.0);
        state.set_typing_target(move |text, range| {
            if !input_enabled.get()
                || !text
                    .slice(range.clone())
                    .chars()
                    .any(|c| matches!(c, '|' | '\n'))
            {
                return None;
            }
            if let Some(model) = typing_source.upgrade()
                && let Ok(snapshot) = model.try_borrow()
                && let Some(current) = snapshot.as_ref()
                && current.projected
                && ropes_are_instances(text, &current.source)
            {
                return grips::typing_origin(text, &current.tables, &range);
            }
            vault::rectangle_origin(&text.to_string(), range)
        });
        state.set_spacer_provider(Some(index.1.clone()), cx);
        let refresh = cx.weak_entity();
        let scheduled = Rc::new(std::cell::Cell::new(false));
        state.set_row_projection(
            move |text, start, line, w| {
                #[cfg(all(test, windows))]
                smoke::input_bench::shaped(start, &line.text);
                #[cfg(all(test, windows))]
                smoke::hit_latency::stage(5);
                let p = projection.borrow();
                if let Some(p) = p.as_ref()
                    && ropes_are_instances(text, &p.source)
                {
                    if !p.active.is_empty()
                        && start < text.len()
                        && !p.window.contains(&start)
                        && !scheduled.replace(true)
                    {
                        let editor = refresh.clone();
                        let flag = scheduled.clone();
                        w.on_next_frame(move |_, cx| {
                            flag.set(false);
                            let _ = editor.update(cx, |_, cx| cx.notify());
                        });
                    }
                    // Reveal the active Markdown syntax without moving its columns.
                    if !p.active.iter().any(|r| r.start <= start && start < r.end) {
                        let blocks = media.blocks.borrow();
                        if let Ok(i) = blocks.binary_search_by_key(&start, |b| b.header.start) {
                            projection::project_block(&blocks[i].header, &p.parts, line, w);
                        } else {
                            projection::project_lists(
                                &p.parts,
                                &media.inline.borrow(),
                                &media.markers.borrow(),
                                p.properties_label.as_deref(),
                                start,
                                line,
                                w,
                            );
                        }
                    }
                    if let Some(width) = media.width() {
                        let mut changed = false;
                        live_table::align(
                            &p.tables,
                            &p.aligned,
                            &mut changed,
                            start,
                            line,
                            width,
                            w,
                        );
                        // A later row may have changed the widths of earlier rows.
                        if changed && !scheduled.replace(true) {
                            let editor = refresh.clone();
                            let flag = scheduled.clone();
                            w.on_next_frame(move |_, cx| {
                                flag.set(false);
                                let _ = editor.update(cx, |_, cx| cx.notify());
                            });
                        }
                    }
                }
            },
            cx,
        );
        state.create_decorations_collection(vec![], cx)
    });
    let code_layer = editor.update(cx, |state, cx| {
        state.create_decorations_collection(vec![], cx)
    });
    let mut matches = MatchLayer::new(editor, cx);
    let mut brackets = BracketLayer::new(editor, cx);
    let mut last_code = None;
    let mut snapshot: Option<Rope> = None;
    let mut projected = false;
    let mut last_properties = None;
    let mut last_property_title = None;
    let mut last_folding = None;
    let mut had_bases = false;
    let mut pdf_viewport = None;
    let choices = index.2.clone();
    let pending_folds = index.4.clone();

    let cache = index.0.clone();
    let inline_media = index.1.clone();
    let mut last = None;
    let mut job = None;
    cx.observe(editor, move |desk, e, cx| {
        e.update(cx, |state, _| state.record_selection_step());
        matches.refresh(&e, desk.appearance.light, cx);
        let state = e.read(cx);
        for pane in desk
            .split
            .iter_mut()
            .chain(desk.grid.branches.iter_mut().map(|(_, p)| p))
        {
            pane.track_hidden(e.entity_id(), &desk.tabs, state.text());
        }
        if desk.live_task_origin.as_ref().is_some_and(|(id, src)| {
            *id == e.entity_id() && !ropes_are_instances(state.text(), src)
        }) {
            desk.live_task_origin = None;
            desk.task_trail = Default::default();
        }
        let live = desk.live_for(e.entity_id());
        let folding = desk.workspace.folding();
        live_input.set(live);
        let mode = desk.workspace.live_property_display();
        let mode_changed = last_properties != Some(mode);
        let property_title = desk.appearance.language.text("Свойства", "Properties");
        if mode_changed {
            inline_media.property_collapsed.set(false);
        }
        if inline_media.property_rows.get() != 0
            && (!live
                || mode != vault::PropertyDisplay::Visible
                || state.is_composing()
                || !state.display_map().is_folded_at(0))
        {
            inline_media.property_rows.set(0);
            e.update(cx, |editor, cx| editor.refresh_spacers(cx));
            cx.notify();
            return;
        }
        if state.is_composing() {
            brackets.clear(cx);
            if snapshot.take().is_some() {
                drop(job.take());
                if let Some(old) = cache.borrow_mut().take() {
                    e.update(cx, |state, cx| old.remove(state, cx));
                }
                last = None;
                last_code = None;
                code_layer.set(vec![], cx);
                layer.set(vec![], cx);
                e.update(cx, |state, cx| {
                    state.set_projected_elements(vec![], cx);
                    inline_media.inline.borrow_mut().clear();
                    inline_media.reset_source();
                    state.set_preview_blocks(vec![], cx);
                    state.set_projected_widths(vec![], cx)
                });
            }
            return;
        }
        let text = state.text();
        if projected != live
            || last_folding != Some(folding)
            || last_property_title != Some(property_title)
            || mode_changed
            || snapshot
                .as_ref()
                .is_none_or(|old| !ropes_are_instances(old, text))
        {
            let source = text.clone();
            projected = live;
            last_properties = Some(mode);
            last_property_title = Some(property_title);
            last_folding = Some(folding);
            if mode_changed {
                choices.borrow_mut().retain(|(name, _), _| name != "---");
            }
            brackets.clear(cx);
            snapshot = Some(source.clone());
            last = None;
            last_code = None;
            code_layer.set(vec![], cx);
            if let Some(old) = cache.borrow_mut().take()
                && (!live || ropes_are_instances(&old.source, &source))
            {
                e.update(cx, |state, cx| {
                    if mode_changed && old.properties_label.is_some() {
                        state.set_folded(0, false, cx);
                    }
                    old.remove(state, cx)
                });
            }
            layer.set(vec![], cx);
            e.update(cx, |state, cx| {
                state.set_projected_elements(vec![], cx);
                inline_media.inline.borrow_mut().clear();
                inline_media.reset_source();
                state.set_preview_blocks(vec![], cx);
                state.set_projected_widths(vec![], cx)
            });
            let saved = choices.clone();
            let result = cache.clone();
            let weak = e.downgrade();
            job = Some(cx.spawn(async move |_, cx| {
                if let Some(delay) = analysis_delay(source.len()) {
                    cx.background_executor().timer(delay).await;
                }
                let input = source.clone();
                let (
                    spans,
                    parts,
                    media,
                    folds,
                    sections,
                    suppressed,
                    tables,
                    samples,
                    properties_label,
                    setext,
                    code,
                    digest,
                    panels,
                    items,
                    indents,
                    list_rows,
                    paragraph_rows,
                    heading_rows,
                    inline_index,
                    brackets,
                ) = cx
                    .background_executor()
                    .spawn(async move {
                        let src = input.to_string();
                        let (mut spans, mut ranges, code, items, inline_index) =
                            vault::indexed_editor_model(&src, live);
                        let tables = if live {
                            vault::table_spans(&src, &mut spans)
                        } else {
                            vec![]
                        };
                        let mut parts = if live {
                            vault::live_projection(&src, &spans)
                        } else {
                            vec![]
                        };
                        if live {
                            callouts::reserve_icons(&spans, &mut parts);
                        }
                        let media = if live {
                            live_media::Sources::parse(&src, &spans)
                        } else {
                            Default::default()
                        };
                        let properties = match (live, mode) {
                            (true, vault::PropertyDisplay::Visible) => vault::live_properties(&src),
                            (true, vault::PropertyDisplay::Hidden) => {
                                vault::live_yaml_end(&src).map(|at| (at, 0))
                            }
                            _ => None,
                        };
                        let properties_label = if let Some((at, count)) = properties {
                            ranges.insert(
                                0,
                                vault::LiveFold {
                                    row: 0,
                                    end: src[..at].lines().count(),
                                    marker: 0,
                                    closed: true,
                                },
                            );
                            parts.insert(0, (0..3, Some('⚙')));
                            Some(if mode == vault::PropertyDisplay::Hidden {
                                String::new()
                            } else {
                                format!("  {property_title} · {count}")
                            })
                        } else {
                            None
                        };
                        let mut folds = folds::split_markers(&src, ranges, &mut parts);
                        let (mut leaves, list_rows) =
                            folds::append_lists(&mut folds, &input, &src, &items);
                        let sections = folds::append_sections(&mut folds, &input, &src, live);
                        folds::append_plain(
                            &mut folds,
                            &input,
                            &src,
                            folding.tab_size,
                            &mut leaves,
                        );
                        let suppressed = folds::apply_preferences(&mut folds, folding, leaves);
                        let samples = live_table::samples(&src, &tables, &parts);
                        let setext: Vec<(Range<usize>, usize)> = spans
                            .iter()
                            .filter_map(|(marker, style)| {
                                let LiveStyle::SetextUnderline { title_start } = style else {
                                    return None;
                                };
                                let row = input.byte_to_line_idx(marker.start, LineType::LF);
                                (row > 0).then_some((*title_start..marker.end, row))
                            })
                            .collect();
                        // Keep all physical heading lines, including Setext titles,
                        // even when decoration shaping is limited to the viewport.
                        let mut heading_rows = spans
                            .iter()
                            .filter_map(|(range, kind)| {
                                let LiveStyle::Heading(level) = kind else {
                                    return None;
                                };
                                let next =
                                    setext.partition_point(|(title, _)| title.end <= range.start);
                                let first = setext
                                    .get(next)
                                    .is_none_or(|(title, _)| title.start >= range.start);
                                Some((
                                    input.byte_to_line_idx(range.start, LineType::LF),
                                    *level,
                                    first,
                                ))
                            })
                            .collect::<Vec<_>>();
                        heading_rows.sort_unstable();
                        heading_rows.dedup_by_key(|row| row.0);
                        let heading_rows: Arc<[(usize, usize, bool)]> = heading_rows.into();
                        let paragraph_rows: Arc<[Range<usize>]> = inline_index
                            .paragraph_breaks()
                            .iter()
                            .map(|bytes| {
                                input.byte_to_line_idx(bytes.start, LineType::LF)
                                    ..input.byte_to_line_idx(bytes.end, LineType::LF)
                            })
                            .collect();
                        let panels = callouts::index(&spans);
                        let indents = projection::list_indents(&src, &items);
                        (
                            spans,
                            parts,
                            media,
                            folds,
                            sections,
                            suppressed,
                            tables,
                            samples,
                            properties_label,
                            setext,
                            Arc::new(code),
                            vault::outline_digest(&src),
                            panels,
                            items,
                            indents,
                            list_rows,
                            paragraph_rows,
                            heading_rows,
                            inline_index,
                            vault::BracketIndex::build(&src),
                        )
                    })
                    .await;
                let _ = weak.update(cx, |s, cx| {
                    if ropes_are_instances(s.text(), &source) {
                        let mut parsed = Snapshot {
                            link_index: Default::default(),
                            brackets,
                            panels,
                            items,
                            indents,
                            list_rows,
                            paragraph_rows,
                            heading_rows,
                            digest,
                            waiting_folds: Default::default(),
                            code: code.clone(),
                            code_ready: false,
                            code_window: 0..0,
                            projected: live,
                            setext,
                            window: 0..0,
                            tables: Arc::new(tables),
                            aligned: RefCell::new(live_table::Layout::new(samples)),
                            dimensions: None,
                            folds,
                            sections,
                            suppressed,
                            folding,
                            properties_label,
                            hovered_list: None,
                            fold_press: None,
                            source,
                            media,
                            spans,
                            inline_index,
                            parts,
                            active: vec![],
                            press: None,
                        };
                        parsed.install(s, &mut saved.borrow_mut(), cx);
                        *result.borrow_mut() = Some(parsed);
                        cx.notify();
                    }
                });
                if code.iter().any(|b| {
                    b.code
                        .as_ref()
                        .is_some_and(|c| syntax::grammar(c).is_some())
                }) {
                    // Show plain monospaced text immediately. A newer edit cancels
                    // this timer and only the matching snapshot accepts the palette.
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(150))
                        .await;
                    let blocks = code.clone();
                    cx.background_executor()
                        .spawn(async move {
                            syntax::prepare(blocks.iter().filter_map(|b| b.code.as_ref()));
                        })
                        .await;
                    let _ = weak.update(cx, |s, cx| {
                        if let Some(snapshot) = result.borrow_mut().as_mut()
                            && Arc::ptr_eq(&snapshot.code, &code)
                            && ropes_are_instances(s.text(), &snapshot.source)
                        {
                            snapshot.code_ready = true;
                            cx.notify();
                        }
                    });
                }
            }));
            return;
        }
        let mut cache = cache.borrow_mut();
        let Some(current) = cache.as_mut() else {
            return;
        };
        if let Some((reset, saved)) = pending_folds.borrow_mut().take()
            && reset == state.display_map().fold_reset()
            && saved.digest == current.digest
        {
            e.update(cx, |editor, cx| {
                current.restore_folds(&saved, editor, &mut choices.borrow_mut(), cx);
            });
            last = None;
            return;
        }
        let style = colors::tasks(desk.appearance.light);
        let em = desk.appearance.note_font() as f32;
        e.update(cx, |editor, cx| {
            editor.set_list_indents(
                current.indents.clone(),
                style.editor_step(live, em).map(px),
                cx,
            );
            let heights = std::array::from_fn(|i| {
                reading::lists::editor_heading_height(style, i + 1, em).map(px)
            });
            editor.set_paragraph_spacing(
                current.paragraph_rows.clone(),
                reading::lists::paragraph_gap(style, em).map(px),
                cx,
            );
            editor.set_heading_heights(
                current.heading_rows.clone(),
                heights,
                px(reading::lists::heading_gap(style, em).unwrap_or_default()),
                cx,
            );
            editor.set_list_spacing(
                current.list_rows.clone(),
                px(reading::lists::spacing(style, em)),
                cx,
            );
        });
        let state = e.read(cx);
        if current.waiting_folds.needs_sync(state) {
            e.update(cx, |editor, cx| current.waiting_folds.apply(editor, cx));
        }
        brackets.refresh(current, &e, desk.appearance.light, cx);
        let state = e.read(cx);
        let text = state.text();
        current.link_index = Arc::downgrade(&desk.v);
        let links = LinkContext::for_editor(desk, e.entity_id());
        if !current.code.is_empty() || (!live && !current.spans.is_empty()) {
            let window = if text.len() < 64 * 1024 {
                0..text.len()
            } else {
                nearby_lines(text, state.visible_row_range(), &current.code_window)
            };
            let key = (
                window,
                desk.appearance.light,
                colors::version(),
                crate::fonts::generation(),
                current.code_ready,
                desk.appearance.note_font(),
                links.clone(),
            );
            if last_code.as_ref() != Some(&key) {
                if !live {
                    layer.set(
                        markdown_styles(&current.spans, &key.0, None, key.1, em, links.as_ref()),
                        cx,
                    );
                }
                code_layer.set(
                    syntax::editor::decorations(&current.code, &key.0, key.1, key.4),
                    cx,
                );
                current.code_window.clone_from(&key.0);
                last_code = Some(key);
            }
        }
        if !live {
            let state = e.read(cx);
            if current.missing_ranges(state) {
                e.update(cx, |editor, cx| {
                    current.install(editor, &mut choices.borrow_mut(), cx)
                });
            } else {
                current.sync_arrows(state, &mut choices.borrow_mut());
            }
            return;
        }
        let state = e.read(cx);
        let text = state.text();
        if inline_media.property_rows.get() != 0 {
            if current.properties_label.is_none() {
                inline_media.property_rows.set(0);
                drop(cache);
                e.update(cx, |editor, cx| editor.refresh_spacers(cx));
                cx.notify();
                return;
            }
            current.parts[0].1 = Some('▾');
        }
        if current.missing_ranges(state) {
            e.update(cx, |editor, cx| {
                current.install(editor, &mut choices.borrow_mut(), cx)
            });
            return;
        }
        // Editing the opening delimiter must expose all property lines as well.
        if current.properties_label.is_some()
            && state.display_map().is_folded_at(0)
            && state.selections().iter().any(|(r, _)| r.start < 4)
        {
            drop(cache);
            e.update(cx, |editor, cx| {
                editor.set_folded(0, false, cx);
            });
            return;
        }
        // Ctrl+End and programmatic selections can land inside a collapsed
        // final callout. Reveal both ends before laying out the caret.
        if !state.display_map().folded_ranges().is_empty() {
            let hidden: Vec<_> = state
                .selections()
                .into_iter()
                .flat_map(|(r, _)| [r.start, r.end])
                .map(|b| text.byte_to_line_idx(b, LineType::LF))
                .filter(|&row| {
                    state.display_map().is_buffer_line_hidden(row)
                        && state
                            .display_map()
                            .folded_ranges()
                            .iter()
                            .any(|r| r.start_line < row && row < r.end_line)
                })
                .collect();
            if !hidden.is_empty() {
                drop(cache);
                e.update(cx, |editor, cx| {
                    for row in hidden {
                        editor.unfold_at(gpui_component::input::Position::new(row as u32, 0), cx);
                    }
                });
                return;
            }
        }
        let active: Vec<_> = state
            .selections()
            .into_iter()
            .map(|(r, _)| lines(text, r))
            .collect();
        let sel = state.selected_range();
        let endpoints = (!sel.is_empty()
            && !current.tables.is_empty()
            && active.len() == 1
            && !state.is_composing())
        .then_some(sel);
        let visible = (!current.media.pdfs.is_empty())
            .then(|| state.visible_row_range())
            .flatten();
        let scroll_pdf = pdf_viewport != visible;
        pdf_viewport = visible;
        let window = live_window(text, state.visible_row_range(), &current.window);
        let key = (
            active,
            desk.appearance.light,
            endpoints,
            window,
            colors::version(),
            crate::fonts::generation(),
            current.hovered_list,
            desk.appearance.note_font(),
            links,
        );
        let arrows = current.sync_arrows(state, &mut choices.borrow_mut());
        if mode == vault::PropertyDisplay::Visible
            && !inline_media.property_collapsed.get()
            && current.properties_label.is_some()
            && state.display_map().is_folded_at(0)
            && (desk.tabs.iter().any(|t| t.e == e)
                || desk.live_views().any(|v| !v.reading && *v.e == e))
            && let Some(height) = current.form_height()
            && inline_media.property_rows.replace(height) != height
        {
            current.parts[0].1 = Some('▾');
            drop(cache);
            last = None;
            e.update(cx, |editor, cx| editor.refresh_spacers(cx));
            cx.notify();
            return;
        }
        if arrows || last.as_ref() != Some(&key) {
            // Removing the final embed also needs a parent render to drop its
            // cached rows and cancel any outstanding queries.
            let has_bases = !current.media.bases.is_empty() || !current.media.queries.is_empty();
            if had_bases && !has_bases {
                cx.notify();
            }
            had_bases = has_bases;
            // The parent owns the render cache and spacer tiles. Repaint it
            // when the caret enters or leaves a figure, even without edits.
            if (!current.media.figures.is_empty() || !current.media.embeds.is_empty() || has_bases)
                && current.active != key.0
            {
                cx.notify();
            }
            let update_titles =
                !current.setext.is_empty() && (last.is_none() || current.active != key.0);
            current.active.clone_from(&key.0);
            current.window.clone_from(&key.3);
            let elements = current.elements(&inline_media);
            current.update_rules(&inline_media, &elements, key.1);
            inline_media
                .panels
                .set(&current.panels, &current.source, key.1);
            e.update(cx, |state, cx| {
                current.install_elements(
                    &inline_media,
                    elements,
                    &key.3,
                    Some(&key.0),
                    key.1,
                    key.7,
                    state,
                    cx,
                );
                if update_titles {
                    state.set_preview_blocks(current.preview_ranges(&inline_media), cx);
                }
            });
            let mut styles = markdown_styles(
                &current.spans,
                &key.3,
                Some(&key.0),
                key.1,
                em,
                key.8.as_ref(),
            );
            current.style_lists(&mut styles, key.1);
            current.style_task_labels(&inline_media, &mut styles, key.1);
            let size = current.style_table_cells(&mut styles, &key.3, key.2.as_ref(), key.1);
            if size != current.dimensions {
                current.dimensions = size;
                cx.notify();
            }
            layer.set(styles, cx);
            last = Some(key);
        }
        if scroll_pdf {
            cx.notify();
        }
    })
    .detach();
    // GPUI activates observers in a deferred effect. A mirror created while
    // reading may never receive focus or a further selection change.
    let weak = editor.downgrade();
    cx.defer(move |cx| {
        let _ = weak.update(cx, |_, cx| cx.notify());
    });
    index
}

pub(super) enum Hit {
    Link(Cmd),
    Footnote(usize, Range<usize>),
    Tag(String, bool),
    Task(usize),
}

fn inline_marker_hit(
    style: &LiveStyle,
    start: usize,
    active: &[Range<usize>],
    projected: bool,
    m: Modifiers,
) -> Option<Hit> {
    let follow = crate::hotkeys::primary(m);
    match style {
        LiveStyle::Tag(name) if projected => Some(Hit::Tag(name.clone(), follow)),
        LiveStyle::Tag(name) if follow && !m.alt => Some(Hit::Tag(name.clone(), m.shift)),
        LiveStyle::Footnote { body, .. }
            if follow || !active.iter().any(|a| a.contains(&start)) =>
        {
            Some(Hit::Footnote(start, body.clone()))
        }
        _ => None,
    }
}

impl Surface<'_> {
    pub(crate) fn each_list_item(
        &self,
        cx: &App,
        mut emit: impl FnMut(usize, &vault::LiveListItem, Option<usize>),
    ) -> Result<(), &'static str> {
        let data = self.live.0.borrow();
        let s = data
            .as_ref()
            .filter(|s| ropes_are_instances(&s.source, self.e.read(cx).text()))
            .ok_or("Wait for editor lists to refresh")?;
        let mut prefixes = s.indents.iter().peekable();
        for item in &s.items {
            while prefixes
                .next_if(|(r, _)| r.end < item.marker.start)
                .is_some()
            {}
            let levels = prefixes
                .peek()
                .filter(|(r, _)| r.end == item.marker.start)
                .map(|(_, levels)| *levels);
            emit(
                s.source.byte_to_line_idx(item.marker.start, LineType::LF),
                item,
                levels,
            );
        }
        Ok(())
    }

    pub(crate) fn each_inline_span(
        &self,
        cx: &App,
        mut emit: impl FnMut(usize, Range<usize>, &LiveStyle),
    ) -> Result<(), &'static str> {
        let data = self.live.0.borrow();
        let s = data
            .as_ref()
            .filter(|s| ropes_are_instances(&s.source, self.e.read(cx).text()))
            .ok_or("Wait for editor links to refresh")?;
        for (range, style) in &s.spans {
            if matches!(
                style,
                LiveStyle::Link(_)
                    | LiveStyle::Tag(_)
                    | LiveStyle::Footnote { .. }
                    | LiveStyle::Task(_)
                    | LiveStyle::HorizontalRule
            ) {
                let row = s.source.byte_to_line_idx(range.start, LineType::LF);
                emit(row, range.clone(), style);
            }
        }
        Ok(())
    }
}

impl Tab {
    pub(crate) fn each_inline_span(
        &self,
        cx: &App,
        emit: impl FnMut(usize, Range<usize>, &LiveStyle),
    ) -> Result<(), &'static str> {
        self.surface().each_inline_span(cx, emit)
    }

    pub(crate) fn visible_base_defs(
        &self,
        limit: usize,
        cx: &App,
    ) -> Result<std::collections::BTreeMap<usize, vault::bases::Embed>, &'static str> {
        self.visible_base_defs_for(limit, None, cx)
    }

    pub(crate) fn visible_base_defs_for(
        &self,
        limit: usize,
        mirror: Option<&Entity<EditorState>>,
        cx: &App,
    ) -> Result<std::collections::BTreeMap<usize, vault::bases::Embed>, &'static str> {
        self.surface().base_defs(limit, mirror, cx)
    }
}

impl Surface<'_> {
    fn base_defs(
        &self,
        limit: usize,
        mirror: Option<&Entity<EditorState>>,
        cx: &App,
    ) -> Result<std::collections::BTreeMap<usize, vault::bases::Embed>, &'static str> {
        let data = self.live.0.borrow();
        let s = data
            .as_ref()
            .filter(|s| ropes_are_instances(self.e.read(cx).text(), &s.source))
            .ok_or("Wait for Live Preview")?;
        let own = mirror.map(|field| {
            let state = field.read(cx);
            state
                .selections()
                .into_iter()
                .map(|(r, _)| lines(state.text(), r))
                .collect::<Vec<_>>()
        });
        let active = own.as_deref().unwrap_or(&s.active);
        Ok(s.media
            .bases
            .iter()
            .take(limit)
            .filter(|b| {
                !active
                    .iter()
                    .any(|a| a.start < b.range.end && b.range.start < a.end)
            })
            .map(|d| (d.first, d.bind(self.path)))
            .collect())
    }
}

impl Tab {
    pub(super) fn surface(&self) -> Surface<'_> {
        Surface {
            path: &self.n.path,
            e: &self.e,
            live: &self.live,
            reading: self.reading,
            target: PaneTarget::Active,
        }
    }
    pub(super) fn live_hit(&self, ev: &ClickEvent, cx: &App) -> Option<Hit> {
        let ClickEvent::Mouse(click) = ev else {
            return None;
        };
        self.surface()
            .release_inline(&click.up, Some(click.down.position), cx)
    }
    pub(super) fn live_press(&self, ev: &MouseDownEvent, cx: &App) {
        self.surface().press_inline(ev, cx)
    }
    pub(super) fn hover_link(
        &self,
        ev: &MouseMoveEvent,
        cx: &App,
    ) -> Option<(vault::PreviewTarget, Option<preview::CardAnchor>)> {
        self.surface().hover_link(ev, cx)
    }
}
impl Surface<'_> {
    fn hover_link(
        &self,
        ev: &MouseMoveEvent,
        cx: &App,
    ) -> Option<(vault::PreviewTarget, Option<preview::CardAnchor>)> {
        if !ev.modifiers.control && !ev.modifiers.platform {
            return None;
        }
        let index = self.live.0.borrow();
        if let Some((target, anchor)) = self.live.1.cards.link_at(ev.position) {
            return Some((target, Some(anchor)));
        }
        match self.target_at(index.as_ref()?, ev.position, ev.modifiers, cx)? {
            Hit::Link(Cmd::Link(from, l)) => Some((vault::PreviewTarget::Link(from, l), None)),
            _ => None,
        }
    }
}

// A soft wrap can put the start and end on different visual rows, or put
// the caret inside a long token for a click in the empty right margin.
pub(crate) fn inline_contains(
    state: &EditorState,
    row: usize,
    range: &Range<usize>,
    position: Point<Pixels>,
) -> bool {
    state
        .row_range_fragments(row, std::slice::from_ref(range))
        .into_iter()
        .any(|(_, bounds)| bounds.contains(&position))
}

struct InlinePress {
    position: Point<Pixels>,
    modifiers: Modifiers,
    action: Hit,
}
impl Surface<'_> {
    // Capture before the caret reveals Markdown and moves the rendered token.
    fn press_inline(&self, ev: &MouseDownEvent, cx: &App) {
        let mut index = self.live.0.borrow_mut();
        let Some(current) = index.as_mut() else {
            return;
        };
        current.press = None;
        if ev.button != MouseButton::Left
            || ev.click_count != 1
            || (ev.modifiers.alt || ev.modifiers.shift)
                && !(ev.modifiers.shift && crate::hotkeys::primary(ev.modifiers))
        {
            return;
        }
        current.press = self
            .target_at(current, ev.position, ev.modifiers, cx)
            .map(|action| InlinePress {
                action,
                position: ev.position,
                modifiers: ev.modifiers,
            });
    }
    fn release_inline(
        &self,
        ev: &MouseUpEvent,
        down: Option<Point<Pixels>>,
        cx: &App,
    ) -> Option<Hit> {
        let mut index = self.live.0.borrow_mut();
        let current = index.as_mut()?;
        let InlinePress {
            position,
            modifiers,
            action,
        } = current.press.take()?;
        let e = self.e.read(cx);
        if ev.button != MouseButton::Left
            || down.is_some_and(|p| p != position)
            || ev.modifiers != modifiers
            || (position.x - ev.position.x).abs() > px(3.)
            || (position.y - ev.position.y).abs() > px(3.)
            || e.is_composing()
            || !ropes_are_instances(e.text(), &current.source)
        {
            return None;
        }
        match action {
            Hit::Link(Cmd::Link(from, target)) => {
                Some(Hit::Link(Cmd::clicked_link(from, target, modifiers, true)))
            }
            Hit::Tag(name, toggle) if !current.projected && !modifiers.alt => {
                Some(Hit::Tag(name, toggle))
            }
            _ if modifiers.shift || modifiers.alt => None,
            _ => Some(action),
        }
    }
    fn target_at(
        &self,
        current: &Snapshot,
        position: Point<Pixels>,
        m: Modifiers,
        cx: &App,
    ) -> Option<Hit> {
        use gpui_component::input::InputHitArea;
        let e = self.e.read(cx);
        let Snapshot { source, spans, .. } = current;
        if e.is_composing() || !ropes_are_instances(e.text(), source) {
            return None;
        }
        let hit = e.hit_test(position)?;
        let InputHitArea::Text { offset, .. } = hit.area else {
            return None;
        };
        if hit.spacer {
            return None;
        }
        let follow = crate::hotkeys::primary(m);
        // A projected play glyph occupies only the original exclamation mark.
        // Leave the caption and the active Markdown source editable.
        if !follow {
            let at = current.parts.partition_point(|(r, _)| r.end < offset);
            for (r, glyph) in current.parts[at..]
                .iter()
                .take_while(|(r, _)| r.start <= offset)
            {
                if *glyph != Some('▶')
                    || r.len() != 1
                    || !current.window.contains(&r.start)
                    || current.active.iter().any(|a| a.contains(&r.start))
                    || !inline_contains(e, hit.row?, r, position)
                {
                    continue;
                }
                let first = spans.partition_point(|(s, _)| s.start < r.end);
                if let Some(target) = spans[first..]
                    .iter()
                    .take_while(|(s, _)| s.start == r.end)
                    .find_map(|(_, style)| match style {
                        LiveStyle::Link(target) => Some(target),
                        _ => None,
                    })
                {
                    return Some(Hit::Link(Cmd::Link(self.path.to_owned(), target.clone())));
                }
            }
        }
        let start = current
            .inline_index
            .hit_scan_start(source.line_to_byte_idx(hit.row?, LineType::LF));
        let i = spans.partition_point(|(r, _)| r.start <= offset);
        for (r, style) in spans[..i].iter().rev() {
            if r.start < start {
                break;
            }
            if r.end < offset {
                continue;
            }
            let action = match style {
                LiveStyle::Tag(_) | LiveStyle::Footnote { .. } => {
                    let Some(hit) =
                        inline_marker_hit(style, r.start, &current.active, current.projected, m)
                    else {
                        continue;
                    };
                    hit
                }
                LiveStyle::Task(_) if !follow => Hit::Task(r.start + 1),
                LiveStyle::Link(target) if follow => {
                    Hit::Link(Cmd::Link(self.path.to_owned(), target.clone()))
                }
                _ => continue,
            };
            if !inline_contains(e, hit.row?, r, position) {
                continue;
            }
            return Some(action);
        }
        None
    }
}
impl Desk {
    pub(super) fn hover_under_pointer(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let hit = self
            .live_views()
            .filter(|v| !v.reading)
            .find_map(|v| Some((v.hover_link(ev, cx)?, v.e.clone())));
        if let Some((target, editor)) = hit {
            self.editor_preview(target, ev, editor, None, cx)
        }
    }
    pub(super) fn hover_editor(
        &mut self,
        id: EntityId,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        self.hover_list(id, Some(ev.position), cx);
        if !self.workspace.page_preview {
            return;
        }
        let hit = self
            .live_views()
            .find(|v| !v.reading && v.e.entity_id() == id)
            .and_then(|v| Some((v.hover_link(ev, cx)?, v.e.clone())));
        if let Some((target, editor)) = hit {
            self.editor_preview(target, ev, editor, None, cx)
        }
    }
    pub(super) fn current_card_anchor(
        &self,
        id: EntityId,
        window: Option<AnyWindowHandle>,
        anchor: &preview::CardAnchor,
        cx: &App,
    ) -> bool {
        self.live_for(id)
            && self.media_views().any(|(owner, view)| {
                owner == window
                    && !view.reading
                    && view.e.entity_id() == id
                    && view.live.0.borrow().as_ref().is_some_and(|s| {
                        ropes_are_instances(&s.source, view.e.read(cx).text())
                            && s.media.notes.as_ref().is_some_and(|page| {
                                anchor.0.ptr_eq(&Arc::downgrade(page))
                                    && page.cards.get(anchor.1).is_some_and(|c| {
                                        s.card_visible(c) && s.media.card_page(c) == anchor.2
                                    })
                            })
                    })
            })
    }

    pub(super) fn reader_preview_editor(
        &self,
        page: &std::sync::Weak<vault::ReadingSources>,
    ) -> Option<Entity<EditorState>> {
        self.live_views()
            .find(|view| {
                view.reading
                    && self
                        .generation(view.target)
                        .is_some_and(|g| page.ptr_eq(&Arc::downgrade(g)))
            })
            .map(|view| view.e.clone())
    }
    pub(super) fn has_live_editor(&self, id: EntityId) -> bool {
        self.live_views()
            .any(|v| !v.reading && v.e.entity_id() == id)
    }
    pub(super) fn press_mirror(&self, id: EntityId, ev: &MouseDownEvent, cx: &App) {
        if let Some(view) = self
            .live_views()
            .find(|v| !v.reading && v.target != PaneTarget::Active && v.e.entity_id() == id)
        {
            view.press_inline(ev, cx)
        }
    }
    pub(super) fn release_mirror(
        &mut self,
        id: EntityId,
        ev: &MouseUpEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self
            .live_views()
            .find(|v| !v.reading && v.target != PaneTarget::Active && v.e.entity_id() == id)
        else {
            return;
        };
        let target = view.target;
        let Some(hit) = view.release_inline(ev, None, cx) else {
            target.focus(self, w, cx);
            return;
        };
        let Some(t) = self.tabs.iter().find(|t| t.n.path == view.path) else {
            return;
        };
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.graph.is_some()
            || t.e.read(cx).is_composing()
            || t.e.read(cx).text() != view.e.read(cx).text()
            || (!self.live_for(id) && !matches!(hit, Hit::Link(_) | Hit::Tag(..)))
        {
            return;
        }
        let editor = t.e.entity_id();
        let source = t.e.read(cx).text().clone();
        if !target.focus(self, w, cx)
            || self.preview()
            || self.special_view()
            || !self
                .tabs
                .get(self.active)
                .is_some_and(|t| t.e.entity_id() == editor && t.e.read(cx).text() == &source)
        {
            return;
        }
        self.apply_inline_hit(editor, hit, w, cx)
    }
    pub(super) fn apply_inline_hit(
        &mut self,
        id: EntityId,
        hit: Hit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match hit {
            Hit::Tag(name, toggle) => self.select_tag(&name, toggle, w, cx),
            Hit::Link(cmd) => self.action(cmd, w, cx),
            Hit::Footnote(at, range) => self.follow_editor_marker(id, at, range, w, cx),
            Hit::Task(mark) => {
                if let Err(err) = self.toggle_live(id, mark, w, cx) {
                    self.status = err;
                    cx.notify()
                }
            }
        }
    }
}
impl Tab {
    // None means there is no trustworthy layout yet. A completed parse
    // with no embeds, by contrast, releases a previously allocated view.
    pub(crate) fn window_block_snapshot(
        &self,
        modules: (bool, bool),
        cx: &App,
    ) -> Option<(Rope, bool)> {
        let e = self.e.read(cx);
        if self.opening || e.is_composing() {
            return None;
        }
        let current = self.live.0.borrow();
        let s = current
            .as_ref()
            .filter(|s| ropes_are_instances(&s.source, e.text()))?;
        Some((
            s.source.clone(),
            (modules.0 && !s.media.bases.is_empty()) || (modules.1 && !s.media.queries.is_empty()),
        ))
    }

    pub(crate) fn window_live_bases(&self, epoch: &Arc<()>, enabled: bool) -> bases::InlineBases {
        let mut blocks = bases::InlineBases::default();
        if let Some(s) = self.live.0.borrow().as_ref() {
            blocks.sync_live(
                &self.n.path,
                epoch,
                if enabled { &s.media.bases } else { &[] },
            );
        }
        blocks
    }
}

impl Snapshot {
    fn card_visible(&self, card: &vault::LiveCard) -> bool {
        !self
            .active
            .iter()
            .any(|a| a.start < card.range.end && card.range.start < a.end)
    }
    fn query_mask(&self, mirror: Option<&EditorState>) -> u64 {
        let own = mirror.map(|field| {
            field
                .selections()
                .into_iter()
                .map(|(r, _)| lines(field.text(), r))
                .collect::<Vec<_>>()
        });
        let active = own.as_deref().unwrap_or(&self.active);
        let mut mask = 0u64;
        for (i, q) in self
            .media
            .queries
            .iter()
            .enumerate()
            .take(vault::bases::LiveQuery::MAX_BLOCKS)
        {
            if !active
                .iter()
                .any(|a| a.start < q.range.end && q.range.start < a.end)
            {
                mask |= 1 << i;
            }
        }
        mask
    }
}

impl Desk {
    pub(crate) fn current_base_defs(
        &self,
        host: bases::Host,
        limit: usize,
        cx: &App,
    ) -> Result<std::collections::BTreeMap<usize, vault::bases::Embed>, &'static str> {
        let (surface, mirror) = self
            .block_surface(host, cx)
            .ok_or("Wait for Live Preview")?;
        surface.base_defs(limit, mirror.as_ref(), cx)
    }

    pub(crate) fn current_queries(
        &self,
        host: bases::Host,
        cx: &App,
    ) -> Result<(Arc<Vec<vault::bases::LiveQuery>>, u64), &'static str> {
        let (surface, mirror) = self
            .block_surface(host, cx)
            .ok_or("Wait for Live Preview")?;
        let data = surface.live.0.borrow();
        let s = data
            .as_ref()
            .filter(|s| ropes_are_instances(&s.source, surface.e.read(cx).text()))
            .ok_or("Wait for Live Preview")?;
        Ok((
            s.media.queries.clone(),
            s.query_mask(mirror.as_ref().map(|e| e.read(cx))),
        ))
    }
}

impl Desk {
    pub(crate) fn linked_block_host(
        &self,
        host: bases::Host,
        cx: &App,
    ) -> Option<(&Tab, Entity<EditorState>)> {
        if !self.live_in_host(host)
            || (matches!(host, bases::Host::Pane(PaneTarget::Active)) && self.graph.is_some())
        {
            return None;
        }
        let link = match host {
            bases::Host::Pane(pane) => self.pane_link(pane)?,
            bases::Host::Window(id) => {
                let v = self.window_blocks.get(&id).filter(|v| v.active)?;
                self.visible_link_editor(id, Some(v.window))?
            }
        };
        let tab = self.link_source(link.source)?;
        if link.inline_preview(cx) != Some(true) {
            return None;
        }
        if let bases::Host::Window(id) = host
            && !self.window_blocks.get(&id)?.linked_live_in(tab, cx)
        {
            return None;
        }
        let (_, editor) = self.linked_input(link, cx).ok()?;
        Some((tab, editor))
    }

    fn render_block_surface(
        &self,
        host: bases::Host,
        cx: &App,
    ) -> Option<(Surface<'_>, Option<Entity<EditorState>>)> {
        // Avoid comparing two full editor buffers on each render of a plain mirror.
        if let bases::Host::Pane(pane) = host
            && let Some(link) = self.pane_link(pane)
        {
            let tab = self.link_source(link.source)?;
            let index = tab.live.0.borrow();
            let snapshot = index.as_ref()?;
            if snapshot.media.bases.is_empty() && snapshot.media.queries.is_empty() {
                return None;
            }
        }
        self.block_surface(host, cx)
    }

    pub(crate) fn block_surface(
        &self,
        host: bases::Host,
        cx: &App,
    ) -> Option<(Surface<'_>, Option<Entity<EditorState>>)> {
        if let Some((tab, editor)) = self.linked_block_host(host, cx) {
            return Some((tab.surface(), Some(editor)));
        }
        let surface = match host {
            bases::Host::Pane(pane) => self.live_views().find(|t| t.target == pane && !t.reading),
            bases::Host::Window(id) => {
                let v = self.window_blocks.get(&id)?;
                let tab = self.window_tab(v.window)?;
                (tab.e.entity_id() == id && v.live_in(tab, cx)).then(|| tab.surface())
            }
        }?;
        Some((surface, None))
    }

    pub(crate) fn sync_live_queries(&mut self, host: bases::Host, cx: &App) -> bool {
        let input = self.render_block_surface(host, cx).and_then(|(t, mirror)| {
            if !self.live_for(t.e.entity_id()) || !self.workspace.search_enabled {
                return None;
            }
            let current = t.live.0.borrow();
            let Some(s) = current.as_ref().filter(|s| {
                !t.e.read(cx).is_composing() && ropes_are_instances(&s.source, t.e.read(cx).text())
            }) else {
                return Some((t.path.to_owned(), None, 0));
            };
            if s.media.queries.is_empty() {
                return None;
            }
            let mask = s.query_mask(mirror.as_ref().map(|e| e.read(cx)));
            Some((t.path.to_owned(), Some(s.media.queries.clone()), mask))
        });
        let Some((owner, queries, mask)) = input else {
            if let Some(blocks) = self.host_queries(host) {
                blocks.clear_live();
            }
            return false;
        };
        let v = self.v.clone();
        let excluded = self.workspace.search.excluded.clone();
        let Some(blocks) = self.host_queries(host) else {
            return false;
        };
        let Some(queries) = queries else {
            return blocks.owns_live(&owner);
        };
        blocks.sync_live(&owner, &queries, mask, &v, &excluded);
        mask != 0
    }

    pub(crate) fn sync_live_bases(&mut self, pane: PaneTarget, cx: &App) -> bool {
        let host = self
            .render_block_surface(bases::Host::Pane(pane), cx)
            .filter(|(t, _)| self.live_for(t.e.entity_id()) && self.workspace.bases)
            .map(|(t, _)| (t.path.to_owned(), t.live.0.clone(), t.e.clone()));
        let epoch = self.window_epoch.clone();
        let Some(slots) = self.reader_bases_mut(pane) else {
            return false;
        };
        if let Some((owner, index, editor)) = host {
            if let Some(s) = index
                .borrow()
                .as_ref()
                .filter(|s| ropes_are_instances(&s.source, editor.read(cx).text()))
            {
                if !s.media.bases.is_empty() {
                    slots.sync_live(&owner, &epoch, &s.media.bases);
                    return true;
                }
            } else if slots.belongs_to(&owner, &epoch) {
                // Parsing or IME in progress. Never render obsolete coordinates,
                // but keep the last views until the new definitions are known.
                return false;
            }
        }
        *slots = Default::default();
        false
    }
    pub(crate) fn focus_base_host(
        &mut self,
        pane: PaneTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(link) = self.pane_link(pane).cloned() {
            return pane.focus(self, w, cx)
                && self
                    .selected_link(false)
                    .is_some_and(|l| Rc::ptr_eq(l, &link));
        }
        if pane == PaneTarget::Active || pane.pane(self).is_some_and(|p| p.state.reading) {
            return self.focus_reader(pane, w, cx);
        }
        let Some(path) = self
            .live_views()
            .find(|t| t.target == pane)
            .map(|t| t.path.to_owned())
        else {
            return false;
        };
        pane.focus(self, w, cx) && self.tabs.get(self.active).is_some_and(|t| t.n.path == path)
    }
    pub(super) fn live_panel(
        &self,
        host: bases::Host,
        row: usize,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        use bases::Host;
        if !self.live_in_host(host) {
            return None;
        }
        let (t, mirror) = self.block_surface(host, cx)?;
        let snap = t.live.0.borrow();
        let s = snap.as_ref()?;
        let editor = t.e.clone();
        if !ropes_are_instances(&s.source, editor.read(cx).text()) || editor.read(cx).is_composing()
        {
            return None;
        }
        let (at, range, panel, title) = if let Some(def) = s
            .media
            .bases
            .iter()
            .find(|d| d.first == row && self.workspace.bases)
        {
            let panel = match host {
                Host::Pane(pane) => self.inline_base(pane, row, cx),
                Host::Window(id) => self.window_base_panel(id, row, cx)?,
            };
            (def.header.start, &def.range, panel, String::new())
        } else {
            let q = s
                .media
                .queries
                .iter()
                .find(|q| q.first == row && self.workspace.search_enabled)?;
            let panel = self.live_query_panel(host, row, &s.media.queries, cx)?;
            let term = q
                .code
                .contents
                .trim()
                .chars()
                .take(100)
                .collect::<String>()
                .replace(['\r', '\n'], " ");
            (q.header.start, &q.range, panel, format!("Поиск · {term}"))
        };
        let linked = mirror.is_some();
        let editor = mirror.unwrap_or(editor);
        let field = editor.read(cx);
        if field.selections().into_iter().any(|(r, _)| {
            let a = lines(field.text(), r);
            a.start < range.end && range.start < a.end
        }) {
            return None;
        }
        let source = field.text().clone();
        let tint = self.selected();
        let edit = div()
            .id("edit-base-source")
            .cursor_pointer()
            .px_2()
            .rounded_sm()
            .hover(move |d| d.bg(tint))
            .child("‹/›  Markdown")
            .on_click(cx.listener(move |desk, _, w, cx| {
                cx.stop_propagation();
                if editor.read(cx).is_composing()
                    || !ropes_are_instances(&source, editor.read(cx).text())
                {
                    return;
                }
                if linked {
                    if !desk
                        .linked_block_host(host, cx)
                        .is_some_and(|(_, e)| e == editor)
                    {
                        return;
                    }
                    if let Host::Pane(pane) = host
                        && !desk.focus_base_host(pane, w, cx)
                    {
                        return;
                    }
                    editor.update(cx, |e, cx| {
                        e.focus(w, cx);
                        e.set_selected_range(at..at, cx);
                    });
                    cx.notify();
                    return;
                }
                let tab = match host {
                    Host::Pane(pane) if desk.focus_base_host(pane, w, cx) => {
                        desk.tabs.get(desk.active)
                    }
                    Host::Window(id) => desk.window_tab(w.window_handle()).filter(|t| {
                        t.e.entity_id() == id
                            && desk
                                .window_blocks
                                .get(&id)
                                .is_some_and(|v| v.live_in(t, cx))
                    }),
                    _ => None,
                };
                if let Some(tab) = tab
                    && tab.e.read(cx).text() == &source
                {
                    tab.e.update(cx, |e, cx| {
                        e.focus(w, cx);
                        e.set_selected_range(at..at, cx)
                    });
                    cx.notify()
                }
            }));
        #[cfg(all(test, windows))]
        let edit = smoke::toolbar_point(edit, 189400 + row);
        Some(
            div()
                .id(("live-base-panel", row))
                .occlude()
                .w_full()
                .h(px(372.))
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(30.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .text_color(self.accent())
                                .child(title),
                        )
                        .child(edit),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}

pub(super) enum WindowPress {
    Media,
    Picture,
    Block,
    Fold,
    Card,
}

pub(super) enum WindowHit {
    Media(video::Press),
    Picture(String),
    PictureLink(Cmd),
    Card(Arc<vault::LiveNotes>, live_cards::Action),
    Mark(usize),
}

impl Surface<'_> {
    pub(super) fn visible_note_cards(
        &self,
        cx: &App,
    ) -> Result<Option<NoteHighlights>, &'static str> {
        let data = self.live.0.borrow();
        let s = data
            .as_ref()
            .filter(|s| ropes_are_instances(&s.source, self.e.read(cx).text()))
            .ok_or("Wait for Live Preview")?;
        if s.media.embeds.is_empty() {
            return Ok(None);
        }
        if s.media.rebuild || s.media.checking {
            return Err("Wait for embedded notes to refresh");
        }
        let page = s.media.notes.as_ref().ok_or("Wait for embedded notes")?;
        let visible = page
            .cards
            .iter()
            .enumerate()
            .filter(|&(_, c)| s.card_visible(c))
            .map(|(i, c)| (i, s.media.card_page(c)))
            .collect();
        Ok(Some((page.clone(), visible, s.media.notes_generation)))
    }
}

impl Tab {
    pub(super) fn visible_note_cards(
        &self,
        cx: &App,
    ) -> Result<Option<NoteHighlights>, &'static str> {
        self.surface().visible_note_cards(cx)
    }

    pub(super) fn settled_live_notes(&self, cx: &App) -> Option<Arc<vault::LiveNotes>> {
        let current = self.live.0.borrow();
        let s = current.as_ref()?;
        let e = self.e.read(cx);
        if e.is_composing()
            || !ropes_are_instances(e.text(), &s.source)
            || s.media.checking
            || s.media.rebuild
        {
            return None;
        }
        s.media.notes.clone()
    }

    pub(super) fn has_live_card(&self, page: &Arc<vault::LiveNotes>, cx: &App) -> bool {
        let e = self.e.read(cx);
        !e.is_composing()
            && self.live.0.borrow().as_ref().is_some_and(|s| {
                ropes_are_instances(e.text(), &s.source)
                    && s.media.notes.as_ref().is_some_and(|n| Arc::ptr_eq(page, n))
            })
    }

    pub(super) fn window_press(
        &self,
        v: &vault::Vault,
        ev: &MouseDownEvent,
        cx: &App,
    ) -> Option<WindowPress> {
        if self.opening || self.e.read(cx).is_composing() {
            return None;
        }
        let view = self.surface();
        let media = &self.live.1;
        if view.press_media(v, ev, cx) {
            Some(WindowPress::Media)
        } else if media.press_picture(ev) {
            Some(WindowPress::Picture)
        } else if view.press_block(ev, cx) {
            Some(WindowPress::Block)
        } else if view.press_fold(ev, cx) {
            Some(WindowPress::Fold)
        } else if media.cards.press(ev) {
            Some(WindowPress::Card)
        } else {
            None
        }
    }

    pub(super) fn window_release(
        &self,
        press: WindowPress,
        ev: &MouseUpEvent,
        properties: bool,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Option<WindowHit> {
        if self.opening || self.e.read(cx).is_composing() {
            return None;
        }
        let view = self.surface();
        match press {
            WindowPress::Media => view.release_media(ev, cx).map(WindowHit::Media),
            WindowPress::Block => {
                view.release_block(ev, w, cx);
                None
            }
            WindowPress::Fold => {
                view.release_fold(ev, properties, cx);
                None
            }
            WindowPress::Picture => {
                let (path, link) = self.live.1.release_image(ev)?;
                let current = self.live.0.borrow();
                ropes_are_instances(self.e.read(cx).text(), &current.as_ref()?.source)
                    .then(|| link.map_or(WindowHit::Picture(path), WindowHit::PictureLink))
            }
            WindowPress::Card => {
                let (page, action) = self.live.1.cards.release(ev)?;
                if !self.has_live_card(&page, cx) {
                    return None;
                }
                if let live_cards::Action::Task(task) = &action
                    && task.path == self.n.path
                {
                    let current = self.live.0.borrow();
                    let s = current.as_ref()?;
                    return s.spans.iter().find_map(|(r, style)| {
                        (matches!(style,LiveStyle::Task(done) if *done==task.done)
                            && s.source.byte_to_line_idx(r.start, LineType::LF)
                                == task.row as usize)
                            .then_some(WindowHit::Mark(r.start + 1))
                    });
                }
                Some(WindowHit::Card(page, action))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Rope, decorate, lines};
    #[test]
    fn large_note_window_moves_by_complete_lines() {
        let line = "## Тест🧭\n";
        let src = line.repeat(40000);
        let text = Rope::from_str(&src);
        let first = super::live_window(&text, None, &(0..0));
        assert_eq!(first, 0..65 * line.len());
        assert_eq!(super::live_window(&text, Some(3..30), &first), first);
        let last = super::live_window(&text, Some(39980..40001), &first);
        assert_eq!(last, 39916 * line.len()..src.len());
        let src = "**я**\n**т**";
        let spans = vault::live_spans(src);
        let bounds = 7..src.len();
        let out = decorate(&spans, &bounds, &[], false, 16.);
        assert_eq!(out.len(), 3);
        assert_eq!(&src[out[1].range.clone()], "т");
    }
    #[test]
    fn active_callout_line_reveals_its_source_only() {
        let src = "Ж\n> [!tip] Заголовок\n> Текст";
        let text = Rope::from_str(src);
        let spans = vault::live_spans(src);
        let active = lines(&text, 5..5);
        for light in [true, false] {
            let shown = decorate(&spans, &(0..src.len()), &[0..0, active.clone()], light, 16.);
            assert_eq!(shown.len(), 1);
            assert_eq!(shown[0].range.start, src.rfind('>').unwrap());
            let all = decorate(&spans, &(0..src.len()), &[], light, 16.);
            assert_eq!(all.len(), 3);
            assert_eq!(all[0].style.color, shown[0].style.color);
            // Backgrounds are painted by the row layer, not by text runs.
            assert_eq!(super::callouts::index(&spans).len(), 1);
            assert!(all[1].style.font_weight.is_some());
            assert!(all[1].style.color.is_some());
        }
    }
    #[test]
    fn reveal_selected_lines_only() {
        let src = "**A**\n==в==\n`z`";
        let text = Rope::from_str(src);
        let s = vault::live_spans(src);
        let d = decorate(
            &s,
            &(0..src.len()),
            &[lines(&text, 6..src.len())],
            false,
            16.,
        );
        assert_eq!(d.len(), 5);
        assert_eq!(&src[d[1].range.clone()], "A");
        assert_eq!(d[0].style.fade_out, Some(1.));
        assert_eq!(&src[d[3].range.clone()], "в");
        assert!(d[3].style.background_color.is_some());
        assert_eq!(&src[d[4].range.clone()], "z");
        assert!(d[4].font_family.is_some());
        assert_eq!(
            d[4].font_fallbacks,
            Some(crate::fonts::Family::Code.fallbacks())
        );
        let first = decorate(&s, &(0..src.len()), &[lines(&text, 0..0)], true, 16.);
        assert_eq!(first.len(), 7);
        assert_eq!(&src[first[0].range.clone()], "A");
        assert!(first[0].style.font_weight.is_some());
        let (raw, _) = vault::source_editor_model(src);
        let source = super::markdown_styles(&raw, &(0..src.len()), None, true, 16., None);
        assert_eq!(source.len(), 9);
        assert!(source.iter().all(|d| d.style.fade_out.is_none()));
        assert!(source[7].font_family.is_some());
    }
}
