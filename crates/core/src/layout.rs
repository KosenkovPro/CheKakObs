use super::*;
use serde::Deserialize;
use std::collections::BTreeMap;
mod relocate;
pub(crate) use relocate::Moves;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub display: Option<String>,
    /// Logical pixels relative to the work area on this display.
    pub offset: [i32; 2],
    pub size: [u32; 2],
    pub maximized: bool,
}
impl Placement {
    fn valid(&self) -> bool {
        self.size.iter().all(|n| (1..=65536).contains(n))
            && self.display.as_ref().is_none_or(|s| {
                s.len() <= 64 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
            })
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutlineFilter {
    pub query: String,
    pub scroll_y: u32,
}
impl OutlineFilter {
    pub fn valid(&self) -> bool {
        self.query.len() <= 4096
            && !self.query.trim().is_empty()
            && !self.query.chars().any(char::is_control)
            && self.scroll_y <= OutlineState::MAX_SCROLL
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutlineState {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follow_paused: bool,
    #[serde(default, skip_serializing_if = "first_outline_page")]
    pub start: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<OutlineFilter>,
    pub folded: Vec<usize>,
    pub limit: usize,
    /// Distance from the top in logical pixels.
    pub scroll_y: u32,
}
fn first_outline_page(start: &usize) -> bool {
    *start == 0
}
impl OutlineState {
    pub const PAGE: usize = 150;
    pub const MAX_ROWS: usize = 15_000;
    pub const MAX_FOLDS: usize = 65_536;
    pub const MAX_SCROLL: u32 = 16_777_216;
    pub fn valid(&self) -> bool {
        self.filter.as_ref().is_none_or(OutlineFilter::valid)
            && self.start < u32::MAX as usize
            && (Self::PAGE..=Self::MAX_ROWS).contains(&self.limit)
            && self.scroll_y <= Self::MAX_SCROLL
            && self.folded.len() <= Self::MAX_FOLDS
            && self.folded.windows(2).all(|pair| pair[0] < pair[1])
            && self.folded.last().is_none_or(|&i| i < u32::MAX as usize)
    }
}
/// Only source line numbers and a digest of the displayed Markdown are
/// persisted. Bounds must be confirmed against a newly parsed candidate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditorFolds {
    pub digest: [u8; 32],
    // Zero-based header, exclusive end, collapsed. Explicitly open entries
    // are needed for callouts and property headers collapsed by default.
    pub ranges: Vec<(u32, u32, bool)>,
}

impl EditorFolds {
    pub const MAX: usize = 65_536;
    pub fn valid(&self) -> bool {
        self.ranges.len() <= Self::MAX
            && self.ranges.windows(2).all(|p| p[0].0 < p[1].0)
            && self.ranges.iter().all(|&(a, b, _)| b.saturating_sub(a) > 1)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadingFolds {
    pub digest: [u8; 32],
    // In rendered candidate order, bit 0 is a block and bit 1 a callout.
    pub states: Vec<u8>,
}
impl ReadingFolds {
    pub fn valid(&self) -> bool {
        !self.states.is_empty()
            && self.states.len() <= EditorFolds::MAX
            && self.states.iter().all(|&bits| bits <= 3)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DetachedReading {
    pub y: i32,
    pub anchor: Option<(usize, u32)>,
    pub folds: Option<ReadingFolds>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    /// The canonical tab owns the editor mode. Absent in older layouts and
    /// for notes following the vault preference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_override: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detached_reading: Option<DetachedReading>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading_folds: Option<ReadingFolds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor_folds: Option<EditorFolds>,
    /// Shared by every mirror of the canonical editor, keyed by its revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<OutlineState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<Placement>,
    #[serde(default)]
    pub detached: bool,
    /// Index of the selected canonical tab in this detached window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_tab: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_order: Option<usize>,
    pub path: String,
    pub revision: String,
    pub pinned: bool,
    pub selections: Vec<(usize, usize, bool)>,
    /// Only needed when the fixed column differs from the linear selection direction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_anchor_right: Option<bool>,
    pub scroll: (i32, i32),
    /// Top display row in source bytes, plus clipped ten-thousandths of a row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_anchor: Option<(usize, u16)>,
    /// Fraction is relative to the entire source line, including embedded media.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub block_scroll: bool,
    #[serde(default)]
    pub reading_y: i32,
    /// Root note byte offset and clipped pixels in reading mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading_anchor: Option<(usize, u32)>,
    /// Absent in older layouts where mode was shared by the whole group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<bool>,
}

impl View {
    pub fn set_text_anchor(&mut self, anchor: Option<(usize, u16)>) {
        self.scroll_anchor = anchor;
        self.block_scroll = false;
    }

    fn valid_scroll(&self) -> bool {
        self.scroll_anchor
            .map_or(!self.block_scroll, |(_, part)| part < 10_000)
    }

    fn valid_selection(&self) -> bool {
        self.selections.iter().all(|(a, b, _)| a <= b)
            && self.table_anchor_right.is_none_or(|right| {
                matches!(self.selections.as_slice(), [(a, b, back)] if a < b && *back != right)
            })
    }
}

/// Only affects visual emphasis. Traversal and the edge list stay intact.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GraphHighlight {
    #[default]
    Both,
    Incoming,
    Outgoing,
}

impl GraphHighlight {
    fn is_default(&self) -> bool {
        *self == Self::Both
    }

    pub fn includes(self, center: Option<usize>, from: usize, to: usize) -> bool {
        (self != Self::Incoming && center == Some(from))
            || (self != Self::Outgoing && center == Some(to))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphState {
    /// Legacy layouts inherit the window sidebar once, on restore.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_open: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tab_pinned: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follow_note: bool,
    /// None tracks focus, zero binds the main window. Other values are one-based
    /// leader slots in tabs followed by the standalone blank windows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_editor: Option<usize>,
    pub active: bool,
    pub options: graph::Options,
    pub sections: [bool; 4],
    pub colors: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<graph::Group>,
    pub zoom: f32,
    pub pan: [f32; 2],
    pub arrows: bool,
    #[serde(default, skip_serializing_if = "GraphHighlight::is_default")]
    pub highlight: GraphHighlight,
    pub radius: f32,
    pub thickness: f32,
    pub fade: f32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphWindowState {
    pub graph: GraphState,
    pub panel: bool,
    pub placement: Option<Placement>,
}

impl GraphState {
    pub(crate) fn valid(&self) -> bool {
        let o = &self.options;
        (!self.follow_note || o.local.is_some())
            && (self.follow_editor.is_none() || self.follow_note)
            && self.groups.len() <= graph::Group::LIMIT
            && self.groups.iter().all(|g| g.color <= 0xffffff)
            && o.valid_pins()
            && o.local.as_deref().is_none_or(note_path)
            && (graph::Options::MIN_DEPTH..=graph::Options::MAX_DEPTH).contains(&o.depth)
            && (0.0..=2.0).contains(&o.center)
            && (0.0..=50.0).contains(&o.repel)
            && (0.0..=3.0).contains(&o.strength)
            && (25.0..=700.0).contains(&o.distance)
            && (0.1..=150.).contains(&self.zoom)
            && self.pan.iter().all(|v| v.is_finite())
            && (0.4..=3.).contains(&self.radius)
            && (0.3..=4.).contains(&self.thickness)
            && (0.0..=3.).contains(&self.fade)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Split {
    /// Independent viewing state for paths present in both tab groups.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<FileView>,
    /// File displayed in place of the inactive pane's last note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_file: Option<String>,
    /// File tabs assigned to the inactive group, ranked among its notes and blanks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_slots: Vec<(String, usize)>,
    /// Pathless tabs in the inactive pane, independent of the focused pane.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub empty_tabs: Vec<bool>,
    #[serde(default, skip_serializing_if = "EmptySlots::is_empty")]
    pub empty_slots: EmptySlots,
    #[serde(default)]
    pub stacked: bool,
    #[serde(default)]
    pub reading: bool,
    /// Fraction of the workspace occupied by the left or top pane, in thousandths.
    #[serde(default = "half")]
    pub ratio: u16,
    pub down: bool,
    pub second_active: bool,
    pub current: Vec<String>,
    pub other: Vec<View>,
    pub selected: String,
    pub back: Vec<Visit>,
    pub ahead: Vec<Visit>,
}
fn half() -> u16 {
    500
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FileView {
    Board(BoardState),
    Base(BaseState),
    Pdf(PdfState),
}
impl FileView {
    pub fn path_mut(&mut self) -> &mut String {
        match self {
            Self::Board(t) => &mut t.path,
            Self::Base(t) => &mut t.path,
            Self::Pdf(t) => &mut t.path,
        }
    }
    pub fn path(&self) -> &str {
        match self {
            Self::Board(t) => &t.path,
            Self::Base(t) => &t.path,
            Self::Pdf(t) => &t.path,
        }
    }
    fn valid(&self, layout: &Layout) -> bool {
        match self {
            Self::Board(t) => layout.boards.iter().any(|b| b.path == t.path) && t.valid_view(),
            Self::Base(t) => layout.bases.iter().any(|b| b.path == t.path) && t.valid_view(),
            Self::Pdf(t) => layout.pdfs.iter().any(|b| b.path == t.path) && t.valid_view(),
        }
    }
}
/// Indices are local to the exact file revision. Never resolve them against
/// another revision, including a reordered copy of the same Canvas.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSelection {
    pub revision: String,
    pub nodes: Vec<usize>,
    pub primary: Option<usize>,
    pub edge: Option<usize>,
    pub explicit_layer: bool,
}
impl BoardSelection {
    pub const MAX_NODES: usize = 4096;

    fn valid(&self) -> bool {
        if self.revision.len() != 64 || !self.revision.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        match (self.primary, self.edge) {
            (None, Some(_)) => self.nodes.is_empty() && !self.explicit_layer,
            (Some(i), None) => {
                self.nodes.len() <= Self::MAX_NODES
                    && (!self.explicit_layer || self.nodes.len() == 1)
                    && self.nodes.windows(2).all(|w| w[0] < w[1])
                    && self.nodes.binary_search(&i).is_ok()
            }
            _ => false,
        }
    }

    pub fn matches_board(&self, board: &crate::board::Board) -> bool {
        self.revision == board.file_revision()
            && self.valid()
            && self.nodes.last().is_none_or(|&i| i < board.nodes.len())
            && self.edge.is_none_or(|i| i < board.edges.len())
    }
}

impl BoardState {
    fn valid_view(&self) -> bool {
        (0.1..=128.).contains(&self.zoom)
            && self.pan.iter().all(|v| v.is_finite() && v.abs() <= 1e10)
            && self.selection.as_ref().is_none_or(BoardSelection::valid)
    }
}
impl BaseState {
    fn valid_view(&self) -> bool {
        self.view < 128
            && self
                .view_name
                .as_deref()
                .is_none_or(bases::valid_saved_name)
            && self.view_revision.as_ref().is_none_or(|rev| {
                self.view_name.is_none()
                    && rev.len() == 64
                    && rev.bytes().all(|c| c.is_ascii_hexdigit())
            })
            && self.position.as_ref().is_none_or(bases::Position::valid)
            && self.display.as_ref().is_none_or(bases::SavedDisplay::valid)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PdfSpread {
    #[default]
    Single,
    Odd,
    Even,
}

impl PdfSpread {
    fn single(&self) -> bool {
        *self == Self::Single
    }

    pub fn partner(self, page: u32, count: u32) -> Option<u32> {
        if self.single() || page == 0 || page > count || (page == 1 && self == Self::Even) {
            return None;
        }
        if (page % 2 == 1) == (self == Self::Odd) {
            page.checked_add(1).filter(|n| *n <= count)
        } else {
            Some(page - 1)
        }
    }

    pub fn turn(self, page: u32, count: u32, back: bool) -> Option<u32> {
        let other = self.partner(page, count).unwrap_or(page);
        if back {
            let prev = page.min(other).checked_sub(1).filter(|n| *n > 0)?;
            Some(prev.min(self.partner(prev, count).unwrap_or(prev)))
        } else {
            page.max(other).checked_add(1).filter(|n| *n <= count)
        }
    }
}

impl PdfState {
    pub const FIT_WIDTH: i32 = 10;
    pub const FIT_HEIGHT: i32 = 11;

    // Keep legacy preset codes in existing layouts. Other zoom values store
    // integer raster percentages, disjoint from the preset range.
    pub fn zoom_code(percent: i32) -> Option<i32> {
        (25..=400).contains(&percent).then(|| match percent {
            75 | 100 | 125 | 150 | 175 => (percent - 50) / 25,
            _ => percent,
        })
    }

    pub fn zoom_percent(code: i32) -> Option<i32> {
        match code {
            1..=5 => Some(50 + 25 * code),
            25..=400 => Some(code),
            _ => None,
        }
    }

    fn valid_view(&self) -> bool {
        self.sidebar
            .as_ref()
            .is_none_or(crate::PdfSidebarState::valid)
            && self.link.as_ref().is_none_or(crate::PdfLink::valid)
            && self.region.as_ref().is_none_or(crate::PdfRegion::valid)
            && self
                .text_selection
                .as_ref()
                .is_none_or(crate::PdfTextSelection::valid)
            && !(self.region.is_some() && self.text_selection.is_some())
            && self.page > 0
            && (!self.continuous || self.spread.single())
            && match self.zoom {
                Self::FIT_WIDTH => self.scroll[0] == 0,
                Self::FIT_HEIGHT => {
                    self.width_top.is_none() && (self.continuous || self.scroll[1] == 0)
                }
                0 => {
                    self.width_top.is_none()
                        && self.scroll[0] == 0
                        && (self.continuous || self.scroll[1] == 0)
                }
                code => {
                    self.width_top.is_none()
                        && Self::zoom_percent(code).is_some()
                        && self.scroll.iter().all(|&v| v <= 8192)
                }
            }
    }
}
/// Each branch divides a previously created physical slot. The two
/// regular pane IDs (0, 1) move between slots without moving the dividers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupGrid {
    pub order: Vec<usize>,
    pub branches: Vec<(usize, Split)>,
}
impl GroupGrid {
    /// Each cut inserts a new slot immediately after its parent. Keep a linked
    /// order while building the list so deeply nested layouts stay linear.
    pub fn visual_slots<T>(branches: &[(usize, T)]) -> Vec<usize> {
        let mut next = vec![Some(1), None];
        for (parent, _) in branches {
            if *parent >= next.len() {
                return Vec::new();
            }
            let slot = next.len();
            next.push(next[*parent]);
            next[*parent] = Some(slot);
        }
        std::iter::successors(Some(0), |&i| next[i]).collect()
    }

    fn valid(&self, l: &Layout) -> bool {
        let n = self.branches.len() + 2;
        if l.split.is_none()
            || n < 3
            || self.order.len() != n
            || self
                .order
                .iter()
                .copied()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .ne(0..n)
        {
            return false;
        }
        self.branches.iter().enumerate().all(|(i, (slot, s))| {
            let paths = s.other.iter().map(|v| &v.path).collect::<BTreeSet<_>>();
            let files = s
                .file_slots
                .iter()
                .map(|(p, _)| p.as_str())
                .collect::<BTreeSet<_>>();
            let views = s.shared.iter().map(FileView::path).collect::<BTreeSet<_>>();
            *slot < i + 2
                && (150..=850).contains(&s.ratio)
                && s.current.is_empty()
                && paths.len() == s.other.len()
                && s.empty_slots.valid(s.empty_tabs.len(), s.other.len())
                && s.empty_tabs.iter().filter(|&&b| b).count() <= 1
                && (if s.other.is_empty() {
                    s.selected.is_empty()
                        && (s.empty_tabs.contains(&true) || s.selected_file.is_some())
                } else {
                    paths.contains(&s.selected)
                })
                && s.other.iter().all(|v| {
                    !v.detached
                        && v.outline.is_none()
                        && v.window.is_none()
                        && v.window_order.is_none()
                        && v.window_tab.is_none()
                        && v.detached_reading.is_none()
                        && v.reading_folds.as_ref().is_none_or(ReadingFolds::valid)
                        && v.editor_folds.as_ref().is_none_or(EditorFolds::valid)
                        && v.valid_scroll()
                        && v.valid_selection()
                })
                && s.back.iter().chain(&s.ahead).all(Visit::valid)
                && files == views
                && files.len() == s.file_slots.len()
                && views.len() == s.shared.len()
                && s.file_slots.is_sorted_by_key(|(_, pos)| *pos)
                && s.file_slots
                    .iter()
                    .all(|(_, pos)| *pos <= s.other.len() + s.empty_tabs.len())
                && s.shared.iter().all(|v| v.valid(l))
                && s.selected_file
                    .as_ref()
                    .is_none_or(|p| !s.empty_tabs.contains(&true) && files.contains(p.as_str()))
        })
    }
}
impl Split {
    pub fn shared_view(&self, path: &str) -> Option<&FileView> {
        self.shared.iter().find(|t| t.path() == path)
    }
    fn valid(&self, layout: &Layout) -> bool {
        let all: BTreeSet<_> = layout.tabs.iter().map(|t| &t.path).collect();
        let current: BTreeSet<_> = self.current.iter().collect();
        let other: BTreeSet<_> = self.other.iter().map(|t| &t.path).collect();
        (150..=850).contains(&self.ratio)
            && self
                .empty_slots
                .valid(self.empty_tabs.len(), self.other.len())
            && self.empty_tabs.iter().filter(|&&b| b).count() <= 1
            && current.len() == self.current.len()
            && other.len() == self.other.len()
            && if current.is_empty() {
                layout.empty_tabs.contains(&true)
                    || layout.boards.iter().any(|b| b.active)
                    || layout.bases.iter().any(|b| b.active)
                    || layout.pdfs.iter().any(|p| p.active)
                    || layout.graph.as_ref().is_some_and(|g| g.active)
                    || layout.has_foreground_page()
            } else {
                layout
                    .tabs
                    .get(layout.active)
                    .is_some_and(|t| current.contains(&t.path))
            }
            && if other.is_empty() {
                self.selected.is_empty()
                    && (self.empty_tabs.contains(&true) || self.selected_file.is_some())
                    && !self.reading
            } else {
                other.contains(&self.selected)
            }
            && current
                .union(&other)
                .copied()
                .chain(layout.grid.iter().flat_map(|grid| {
                    grid.branches
                        .iter()
                        .flat_map(|(_, p)| p.other.iter().map(|v| &v.path))
                }))
                .collect::<BTreeSet<_>>()
                == all
            && self.other.iter().all(|v| {
                !v.detached
                    && v.outline.is_none()
                    && v.window_tab.is_none()
                    && v.window_order.is_none()
                    && v.window.is_none()
                    && v.detached_reading.is_none()
                    && v.reading_folds.as_ref().is_none_or(ReadingFolds::valid)
                    && v.editor_folds.as_ref().is_none_or(EditorFolds::valid)
                    && v.valid_scroll()
                    && v.valid_selection()
            })
            && self.back.iter().chain(&self.ahead).all(Visit::valid)
    }

    /// A copy takes over open views, but history still points to the original.
    pub fn retarget_copy(&mut self, old: &str, copy: &Note) {
        for path in self
            .current
            .iter_mut()
            .chain(self.file_slots.iter_mut().map(|(p, _)| p))
            .chain(self.selected_file.iter_mut())
            .chain(self.shared.iter_mut().map(FileView::path_mut))
            .chain(std::iter::once(&mut self.selected))
        {
            if path == old {
                path.clone_from(&copy.path);
            }
        }
        for view in self.other.iter_mut().filter(|v| v.path == old) {
            view.path.clone_from(&copy.path);
            view.revision.clone_from(&copy.rev);
        }
    }

    fn paths_mut(&mut self) -> impl Iterator<Item = &mut String> {
        self.current
            .iter_mut()
            .chain(
                self.back
                    .iter_mut()
                    .chain(&mut self.ahead)
                    .map(Visit::path_mut),
            )
            .chain(self.file_slots.iter_mut().map(|(p, _)| p))
            .chain(self.selected_file.iter_mut())
            .chain(self.shared.iter_mut().map(FileView::path_mut))
            .chain(std::iter::once(&mut self.selected))
            .chain(self.other.iter_mut().map(|v| &mut v.path))
    }

    pub fn rename(&mut self, old: &str, new: &str) {
        for path in self.paths_mut() {
            if let Some(next) = crate::relocated(path, old, new) {
                *path = next;
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaseState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<bases::SavedDisplay>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_name: Option<String>,
    /// For a numbered selection with no unique name, a slot is meaningful
    /// only within the exact file revision from which it was chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<bases::Position>,
    pub path: String,
    pub view: usize,
    pub active: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<BoardSelection>,
    pub path: String,
    pub zoom: f32,
    pub pan: [f32; 2],
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PdfState {
    #[serde(default, skip_serializing_if = "PdfSpread::single")]
    pub spread: PdfSpread,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub continuous: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar: Option<crate::PdfSidebarState>,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<crate::PdfLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<crate::PdfRegion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_selection: Option<crate::PdfTextSelection>,
    pub page: u32,
    pub zoom: i32,
    /// Top of viewport as a fraction of page height, scaled to u16::MAX.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_top: Option<u16>,
    #[serde(default, skip_serializing_if = "zero_scroll")]
    pub scroll: [u16; 2],
    pub active: bool,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowOutline {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follow_paused: bool,
    #[serde(default, skip_serializing_if = "first_outline_page")]
    pub start: usize,
    pub path: String,
    pub revision: String,
    pub folded: Vec<usize>,
    pub limit: usize,
    pub scroll_y: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowTags {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controls_scroll_y: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<TagPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filtered: Option<FilteredTags>,
    pub tree: bool,
    pub frequency: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverse: bool,
    pub limit: usize,
    pub collapsed: Vec<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagPosition {
    pub cursor: Option<String>,
    pub scroll_y: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilteredTags {
    pub query: String,
    pub limit: usize,
    pub collapsed: Vec<String>,
    pub position: Option<TagPosition>,
}

impl WindowTags {
    pub const MAX_BYTES: usize = 65536;
    fn valid(&self) -> bool {
        let list = |limit: usize, collapsed: &[String], position: Option<&TagPosition>| {
            (150..=OutlineState::MAX_ROWS).contains(&limit)
                && collapsed.len() <= 4096
                && collapsed.windows(2).all(|p| p[0] < p[1])
                && collapsed
                    .iter()
                    .all(|s| !s.is_empty() && WindowPanel::filter_valid(s))
                && collapsed.iter().map(String::len).sum::<usize>() <= Self::MAX_BYTES
                && position.is_none_or(|p| {
                    p.scroll_y <= OutlineState::MAX_SCROLL
                        && p.cursor
                            .as_ref()
                            .is_none_or(|s| !s.is_empty() && WindowPanel::filter_valid(s))
                })
        };
        self.controls_scroll_y
            .is_none_or(|y| y <= OutlineState::MAX_SCROLL)
            && list(self.limit, &self.collapsed, self.position.as_ref())
            && self.filtered.as_ref().is_none_or(|f| {
                !f.query.trim().trim_start_matches('#').is_empty()
                    && WindowPanel::filter_valid(&f.query)
                    && list(f.limit, &f.collapsed, f.position.as_ref())
            })
    }
}
/// Paths identify the first source on each page, even after reordering.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FooterPosition {
    #[serde(default, skip_serializing_if = "FooterPosition::no_excerpts")]
    pub excerpts: [Option<crate::mentions::ExcerptPosition>; 2],
    pub anchors: [Option<String>; 2],
    pub exceptions: [BTreeSet<String>; 2],
    pub scroll: u32,
}

impl FooterPosition {
    fn no_excerpts(pages: &[Option<crate::mentions::ExcerptPosition>; 2]) -> bool {
        pages.iter().all(Option::is_none)
    }
    pub const MAX_FOLDS: usize = 512;
    pub const MAX_SCROLL: u32 = 16_777_216;
    pub fn valid_source(path: &str) -> bool {
        SearchPosition::valid_path(path)
            && path.rsplit_once('.').is_some_and(|(_, ext)| {
                ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("canvas")
            })
    }
    fn valid(&self) -> bool {
        self.scroll <= Self::MAX_SCROLL
            && self.excerpts.iter().flatten().all(|pos| pos.valid())
            && self
                .exceptions
                .iter()
                .all(|paths| paths.len() <= Self::MAX_FOLDS)
            && self
                .anchors
                .iter()
                .flatten()
                .chain(self.exceptions.iter().flatten())
                .all(|path| Self::valid_source(path))
    }
}

/// Display preferences only. A restored document never carries pending edits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentFooter {
    pub visible: bool,
    pub height: u16,
    pub options: WindowBacklinks,
    pub show_filter: bool,
    pub filter: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<FooterPosition>,
}

impl DocumentFooter {
    pub const DEFAULT: u16 = 276;
    pub const MIN: u16 = 128;
    pub const MAX: u16 = 960;

    pub fn new(visible: bool) -> Self {
        Self {
            visible,
            height: Self::DEFAULT,
            options: WindowBacklinks::default(),
            show_filter: false,
            filter: String::new(),
            position: None,
        }
    }

    fn valid(&self) -> bool {
        (Self::MIN..=Self::MAX).contains(&self.height)
            && WindowPanel::filter_valid(&self.filter)
            && self.position.as_ref().is_none_or(FooterPosition::valid)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowBacklinks {
    pub order: SearchOrder,
    pub expanded: bool,
    pub collapsed: bool,
    pub folded: [bool; 2],
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowPanel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion_position: Option<SuggestionPosition>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outgoing_folded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outgoing_position: Option<OutgoingPosition>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub catalog_active: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub catalog_by_count: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub catalog_reverse: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub catalog_filter: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_position: Option<CatalogPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub companion: Option<RightTab>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub docked: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub navigation_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<WindowTags>,
    #[serde(default)]
    pub backlink_options: WindowBacklinks,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mention_options: Option<WindowBacklinks>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mention_filter: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_mention_filter: bool,
    pub kind: RightTab,
    pub visible: bool,
    /// Legacy snapshots have a single binding for every note inspector.
    pub pin: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pins: BTreeMap<RightTab, String>,
    /// Outline, outgoing links, footnotes and properties have independent searches.
    pub filters: [String; 4],
    pub backlinks: String,
    pub show_filter: bool,
    pub outline: Option<WindowOutline>,
}
/// Catalog anchors are fingerprints, never raw property names or file paths.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogPosition {
    pub page_start: usize,
    pub unused_limit: usize,
    pub scroll_y: u32,
    pub selected: Option<([u8; 32], Option<[u8; 32]>)>,
    pub unused: Option<[u8; 32]>,
    pub expanded: Option<([u8; 32], [u8; 32])>,
}
impl CatalogPosition {
    pub fn valid(&self) -> bool {
        self.page_start < u32::MAX as usize
            && (1..=OutlineState::MAX_ROWS).contains(&self.unused_limit)
            && self.scroll_y <= OutlineState::MAX_SCROLL
            && (self.unused.is_none() || (self.selected.is_none() && self.page_start == 0))
    }
}
/// Only navigation metadata is persisted. Never store excerpts or a link
/// target to be followed as part of restoring a workspace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutgoingPosition {
    pub binding: String,
    pub start: usize,
    pub limit: usize,
    pub expanded: Option<(usize, usize)>,
    pub selected: Option<(usize, Option<usize>)>,
    pub scroll_y: u32,
}
/// Only fingerprints of the source, candidate and diagnostic. A restore always
/// rebuilds suggestions and never opens a target or writes a replacement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestionPosition {
    pub binding: String,
    pub choice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    pub selected: bool,
    pub folded: bool,
}
impl SuggestionPosition {
    pub fn valid(&self) -> bool {
        let digest = |s: &String| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit());
        digest(&self.binding)
            && self.choice.as_ref().is_none_or(digest)
            && self.issue.as_ref().is_none_or(digest)
            && (!self.selected || (self.choice.is_some() && !self.folded))
    }
}
impl OutgoingPosition {
    pub fn valid(&self) -> bool {
        let index = |n: usize| n < u32::MAX as usize;
        self.binding.len() == 64
            && self.binding.bytes().all(|c| c.is_ascii_hexdigit())
            && (1..=OutlineState::MAX_ROWS).contains(&self.limit)
            && index(self.start)
            && self.start.checked_add(self.limit).is_some()
            && self.scroll_y <= OutlineState::MAX_SCROLL
            && self.expanded.is_none_or(|(i, j)| index(i) && index(j))
            && self
                .selected
                .is_none_or(|(i, j)| index(i) && j.is_none_or(index))
    }
}
impl WindowPanel {
    pub fn target(&self, kind: RightTab) -> Option<&String> {
        self.pins.get(&kind.pin_group()?).or(self.pin.as_ref())
    }

    pub fn filter_valid(query: &str) -> bool {
        query.len() <= 4096 && !query.chars().any(char::is_control)
    }
    fn valid(&self, sources: &BTreeMap<&str, &str>) -> bool {
        self.suggestion_position
            .as_ref()
            .is_none_or(SuggestionPosition::valid)
            && self
                .outgoing_position
                .as_ref()
                .is_none_or(OutgoingPosition::valid)
            && self
                .catalog_position
                .as_ref()
                .is_none_or(CatalogPosition::valid)
            && self
                .navigation_percent
                .is_none_or(|p| (20..=80).contains(&p))
            && self.docked.iter().all(|key| {
                matches!(
                    key.as_str(),
                    "properties"
                        | "outline"
                        | "backlinks"
                        | "outgoing"
                        | "mentions"
                        | "tags"
                        | "footnotes"
                        | "history"
                )
            })
            && self.width.is_none_or(|n| (160..=600).contains(&n))
            && self.tags.as_ref().is_none_or(WindowTags::valid)
            && self
                .pin
                .as_ref()
                .is_none_or(|p| sources.contains_key(p.as_str()))
            && (self.pin.is_none() || self.pins.is_empty())
            && self.pins.iter().all(|(kind, path)| {
                kind.pin_group() == Some(*kind) && sources.contains_key(path.as_str())
            })
            && Self::filter_valid(&self.catalog_filter)
            && self.filters.iter().all(|q| Self::filter_valid(q))
            && Self::filter_valid(&self.backlinks)
            && Self::filter_valid(&self.mention_filter)
            && self.outline.as_ref().is_none_or(|o| {
                sources.get(o.path.as_str()).copied() == Some(o.revision.as_str())
                    && self.target(RightTab::Outline).is_none_or(|p| p == &o.path)
                    && (1..=OutlineState::MAX_ROWS).contains(&o.limit)
                    && o.start < u32::MAX as usize
                    && o.scroll_y <= OutlineState::MAX_SCROLL
                    && o.folded.len() <= OutlineState::MAX_FOLDS
                    && o.folded.windows(2).all(|p| p[0] < p[1])
                    && o.folded.last().is_none_or(|&i| i < u32::MAX as usize)
            })
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowSearch {
    #[serde(default, skip_serializing_if = "LayoutSearch::inherited")]
    pub search_display: LayoutSearch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_order: Option<crate::TreeOrder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_file: Option<bool>,
    /// Remember the last navigation tab while its side is collapsed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_navigation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmark_position: Option<BookmarkPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_position: Option<TreePosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u16>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bookmarks_visible: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub files_visible: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_folds: Vec<String>,
    pub query: String,
    pub visible: bool,
    pub case_sensitive: bool,
    pub offset: usize,
    pub selected: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<SearchPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<SearchViewport>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub exceptions: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapsed: Option<bool>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MainSearch {
    pub offset: usize,
    pub position: Option<SearchPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<SearchViewport>,
    pub collapsed: bool,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub exceptions: BTreeSet<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchViewport {
    pub position: SearchPosition,
    pub heading: bool,
    pub inset: u32,
}

impl SearchViewport {
    fn valid(&self) -> bool {
        self.position.valid() && self.inset <= OutlineState::MAX_SCROLL
    }
}

impl MainSearch {
    pub fn valid(&self) -> bool {
        self.offset <= 10_000_000
            && self.offset.is_multiple_of(WindowSearch::PAGE)
            && self.position.as_ref().is_none_or(SearchPosition::valid)
            && self.viewport.as_ref().is_none_or(SearchViewport::valid)
            && self.exceptions.len() <= WindowSearch::PAGE
            && self
                .exceptions
                .iter()
                .all(|path| SearchPosition::valid_path(path))
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BookmarkPosition {
    pub selected: Option<String>,
    pub top: Option<String>,
    pub fraction: u16,
    pub scroll_y: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TreePosition {
    pub cursor: Option<String>,
    pub anchor: Option<String>,
    pub selected: std::collections::BTreeSet<String>,
    pub top: Option<String>,
    pub fraction: u16,
    pub scroll_y: u32,
}

impl TreePosition {
    pub fn valid(&self) -> bool {
        let mut bytes = 0;
        self.scroll_y <= OutlineState::MAX_SCROLL
            && self.fraction < 1000
            && (self.top.is_some() || self.fraction == 0)
            && self.selected.len() <= WindowSearch::MAX_FOLDS
            && self
                .selected
                .iter()
                .chain(&self.cursor)
                .chain(&self.anchor)
                .chain(&self.top)
                .all(|p| {
                    bytes += p.len();
                    bytes <= WindowSearch::MAX_FOLD_BYTES
                        && SearchPosition::valid_path(p.strip_suffix('/').unwrap_or(p))
                })
    }
}

impl BookmarkPosition {
    fn valid(&self) -> bool {
        self.scroll_y <= OutlineState::MAX_SCROLL
            && self.fraction < 1000
            && (self.top.is_some() || self.fraction == 0)
            && [&self.selected, &self.top]
                .into_iter()
                .flatten()
                .all(|key| {
                    key.len() == 64
                        && key
                            .bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                })
    }
}

impl WindowSearch {
    pub fn navigation_key(&self) -> Option<&'static str> {
        if self.files_visible {
            Some("files")
        } else if self.bookmarks_visible {
            Some("bookmarks")
        } else if self.visible {
            Some("search")
        } else {
            SidebarTabs::NAVIGATION
                .iter()
                .copied()
                .find(|&k| self.last_navigation.as_deref() == Some(k))
        }
    }

    pub const PAGE: usize = 200;
    pub const MAX_FOLDS: usize = 4096;
    pub const MAX_FOLD_BYTES: usize = 65536;
    pub fn valid_fold(path: &str) -> bool {
        path.strip_suffix('/')
            .is_some_and(SearchPosition::valid_path)
    }
    pub fn valid(&self) -> bool {
        WindowPanel::filter_valid(&self.query)
            && self
                .last_navigation
                .as_deref()
                .is_none_or(|key| self.navigation_key() == Some(key))
            && self
                .viewport
                .as_ref()
                .is_none_or(|v| !self.query.trim().is_empty() && v.valid())
            && self.file_folds.len() <= Self::MAX_FOLDS
            && self.file_folds.windows(2).all(|p| p[0] < p[1])
            && self.tree_position.as_ref().is_none_or(TreePosition::valid)
            && self
                .bookmark_position
                .as_ref()
                .is_none_or(BookmarkPosition::valid)
            && self.file_folds.iter().all(|p| Self::valid_fold(p))
            && self.file_folds.iter().map(String::len).sum::<usize>() <= Self::MAX_FOLD_BYTES
            && self.width.is_none_or(|n| (160..=600).contains(&n))
            && [self.visible, self.bookmarks_visible, self.files_visible]
                .into_iter()
                .filter(|v| *v)
                .count()
                <= 1
            && self.offset <= 10_000_000
            && self.offset.is_multiple_of(Self::PAGE)
            && self.selected <= 1_000_000
            && self
                .position
                .as_ref()
                .is_none_or(|p| !self.query.trim().is_empty() && p.valid())
            && self.exceptions.len() <= Self::PAGE
            && self
                .exceptions
                .iter()
                .all(|path| SearchPosition::valid_path(path))
            && (self.exceptions.is_empty()
                || (self.collapsed.is_some() && !self.query.trim().is_empty()))
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MainPanel {
    #[serde(default, skip_serializing_if = "LayoutSearch::inherited")]
    pub search_display: LayoutSearch,
    /// Absent values keep following the vault's file explorer preferences.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_order: Option<crate::TreeOrder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_file: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmark_position: Option<BookmarkPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_position: Option<TreePosition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggestion_position: Option<SuggestionPosition>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub outgoing_folded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outgoing_position: Option<OutgoingPosition>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub catalog_active: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub catalog_by_count: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub catalog_reverse: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub catalog_filter: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_position: Option<CatalogPosition>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub companion: Option<RightTab>,
    pub outgoing: String,
    pub properties: String,
    pub footnotes: String,
    pub backlinks: String,
    pub show_filter: bool,
    pub backlink_options: WindowBacklinks,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mention_options: Option<WindowBacklinks>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mention_filter: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub show_mention_filter: bool,
    pub tags: Option<WindowTags>,
}
/// Only presentation fields are layout-local. History and exclusions are
/// always taken from the current vault, including in detached editors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutSearch {
    pub order: Option<SearchOrder>,
    pub explain: Option<bool>,
    pub collapsed: Option<bool>,
    pub extended: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct SearchView {
    pub order: SearchOrder,
    pub explain: bool,
    pub collapsed: bool,
    pub extended: bool,
}

impl LayoutSearch {
    /// Resolve only explicit presentation overrides. Keep the two stored
    /// layers separate so later changes to the parent can still propagate.
    pub fn over(self, parent: Self) -> Self {
        Self {
            order: self.order.or(parent.order),
            explain: self.explain.or(parent.explain),
            collapsed: self.collapsed.or(parent.collapsed),
            extended: self.extended.or(parent.extended),
        }
    }

    pub fn inherited(&self) -> bool {
        *self == Self::default()
    }

    pub fn resolve(&self, base: &crate::SearchPreferences) -> SearchView {
        SearchView {
            order: self.order.unwrap_or(base.order),
            explain: self.explain.unwrap_or(base.explain),
            collapsed: self.collapsed.unwrap_or(base.collapsed),
            extended: self.extended.unwrap_or(base.extended),
        }
    }

    pub fn preferences(&self, base: &crate::SearchPreferences) -> crate::SearchPreferences {
        let view = self.resolve(base);
        crate::SearchPreferences {
            order: view.order,
            explain: view.explain,
            collapsed: view.collapsed,
            extended: view.extended,
            ..base.clone()
        }
    }
}

impl MainPanel {
    fn valid(&self) -> bool {
        if !self
            .bookmark_position
            .as_ref()
            .is_none_or(BookmarkPosition::valid)
            || !self.tree_position.as_ref().is_none_or(TreePosition::valid)
        {
            return false;
        }
        if !matches!(
            self.companion,
            None | Some(
                RightTab::Outline
                    | RightTab::Tags
                    | RightTab::Footnotes
                    | RightTab::Outgoing
                    | RightTab::Properties
                    | RightTab::Backlinks
                    | RightTab::Mentions
                    | RightTab::History
            )
        ) {
            return false;
        }
        [
            &self.outgoing,
            &self.properties,
            &self.catalog_filter,
            &self.footnotes,
            &self.backlinks,
            &self.mention_filter,
        ]
        .iter()
        .all(|q| WindowPanel::filter_valid(q))
            && self
                .suggestion_position
                .as_ref()
                .is_none_or(SuggestionPosition::valid)
            && self
                .outgoing_position
                .as_ref()
                .is_none_or(OutgoingPosition::valid)
            && self
                .catalog_position
                .as_ref()
                .is_none_or(CatalogPosition::valid)
            && self.tags.as_ref().is_none_or(WindowTags::valid)
    }
    fn empty(&self) -> bool {
        self == &Self::default()
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuickTab {
    pub query: String,
    pub offset: usize,
    pub selected: usize,
    /// Relative path used only to locate a result within the current catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}
impl QuickTab {
    pub const PAGE: usize = 100;
    pub fn valid(&self) -> bool {
        WindowPanel::filter_valid(&self.query)
            && self.offset <= 10_000_000
            && self.offset.is_multiple_of(Self::PAGE)
            && self.selected < Self::PAGE
            && self.path.as_deref().is_none_or(SearchPosition::valid_path)
    }
    pub fn relocate(&mut self, old: &str, new: &str) {
        if old.ends_with('/') && new.ends_with('/') {
            let scope = crate::quick::SwitcherQuery::parse(&self.query);
            if let Some(folder) = scope.folder.as_deref().filter(|s| !s.is_empty())
                && let Some(moved) = crate::relocated(&format!("{folder}/"), old, new)
                && let Some(query) = scope.with_folder(&moved)
                && WindowPanel::filter_valid(&query)
            {
                self.query = query;
            }
        }
        if let Some(path) = self
            .path
            .as_deref()
            .and_then(|p| crate::relocated(p, old, new))
        {
            self.path = SearchPosition::valid_path(&path).then_some(path);
        }
    }
    pub fn remember(&mut self, offset: usize, selected: usize, path: Option<&str>) {
        self.offset = offset;
        self.selected = selected;
        // An untouched blank tab must stay blank when moved into the main window.
        self.path = path
            .filter(|_| {
                !self.query.is_empty() || offset != 0 || selected != 0 || self.path.is_some()
            })
            .filter(|p| SearchPosition::valid_path(p))
            .map(str::to_owned);
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlankWindow {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stacked: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub quick_tabs: BTreeMap<usize, QuickTab>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<WindowSearch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<WindowPanel>,
    /// Indices are local to the pathless slots of this window.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mirrors: BTreeMap<usize, Visit>,
    pub window: Option<Placement>,
    pub tabs: Vec<bool>,
}
/// A standalone preview has no corresponding file tab or playback session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaWindowState {
    pub window: Placement,
    /// Restore the window without starting the shared player.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_position: Option<AudioPosition>,
    /// Original segment remains independent of the resume point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_segment: Option<String>,
    /// None means fit to the viewport. 1000 means native size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom_milli: Option<u16>,
    #[serde(default)]
    pub scroll: [u32; 2],
}
impl MediaWindowState {
    pub fn segment(&self) -> Option<MediaTime> {
        let fragment = self.audio_segment.as_deref()?;
        if fragment.len() > 64 {
            return None;
        }
        let time = MediaTime::parse(fragment).ok()?;
        (time.fragment() == fragment).then_some(time)
    }

    fn valid(&self, path: &str) -> bool {
        if path.contains(['\\', ':', '\0'])
            || path.split('/').any(|p| p.is_empty() || p.starts_with('.'))
            || !self.window.valid()
        {
            return false;
        }
        let picture = pictures::is_image(path);
        if self.audio_position.is_some_and(|p| {
            !playback::supported(path) || !p.valid(self.segment().unwrap_or_default())
        }) {
            return false;
        }
        if self.audio_segment.is_some() && (!playback::supported(path) || self.segment().is_none())
        {
            return false;
        }
        match self.zoom_milli {
            Some(zoom) => {
                picture
                    && (10..=8000).contains(&zoom)
                    && self.scroll.iter().all(|&p| p <= i32::MAX as u32)
            }
            None => (picture || playback::supported(path)) && self.scroll == [0; 2],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LinkedSizes {
    pub width: Option<u16>,
    pub group_height: Option<u16>,
    pub window_height: Option<u16>,
}
impl LinkedSizes {
    pub const WIDTH: std::ops::RangeInclusive<u16> = 160..=720;
    pub const HEIGHT: std::ops::RangeInclusive<u16> = 150..=800;
    fn valid(&self) -> bool {
        self.width.is_none_or(|v| Self::WIDTH.contains(&v))
            && [self.group_height, self.window_height]
                .into_iter()
                .flatten()
                .all(|v| Self::HEIGHT.contains(&v))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadingSearch {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub body_only: bool,
    pub query: String,
    pub sensitive: bool,
    pub whole: bool,
    pub selected: usize,
}

impl ReadingSearch {
    pub fn valid(&self) -> bool {
        WindowPanel::filter_valid(&self.query) && self.selected <= 100_000_000
    }
}

/// A paused playback position, independent of the original media fragment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct VideoPlayback {
    pub position_ms: u64,
    pub volume_percent: u32,
    pub speed_percent: u32,
    pub muted: bool,
}
impl VideoPlayback {
    pub fn valid(self, time: MediaTime) -> bool {
        let (start, end) = time.milliseconds();
        self.position_ms >= start
            && self.position_ms <= 9_007_199_254_740_991
            && end.is_none_or(|stop| self.position_ms < stop)
            && self.volume_percent <= 100
            && matches!(self.speed_percent, 50 | 75 | 100 | 125 | 150 | 175 | 200)
    }
}

/// Only explicitly remembered page destinations. Restoring a layout never loads them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageState {
    /// Restore the destination in this window only after explicit loading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<Placement>,
    pub group: usize,
    pub selected: bool,
    pub pinned: bool,
    pub target: String,
    /// Legacy field name. None for HTTP(S), Some for local media, empty for images.
    pub video_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback: Option<VideoPlayback>,
}

impl PageState {
    /// Mixed containers in existing sessions are video until the worker probes them.
    pub fn local_kind(path: &str) -> Option<LocalMedia> {
        if crate::mixed_container(path) {
            return Some(LocalMedia::Video);
        }
        Vault::media_extension(path).filter(|kind| *kind != LocalMedia::Pdf)
    }

    pub fn kind(&self) -> &'static str {
        if self.video_time.is_some() && crate::mixed_container(&self.target) {
            return "media";
        }
        match self
            .video_time
            .as_ref()
            .and_then(|_| Self::local_kind(&self.target))
        {
            Some(LocalMedia::Picture) => "image",
            Some(LocalMedia::Audio) => "audio",
            Some(LocalMedia::Video) => "video",
            _ => "web",
        }
    }

    pub fn valid(&self, groups: usize) -> bool {
        if !(1..=groups).contains(&self.group) || self.window.as_ref().is_some_and(|p| !p.valid()) {
            return false;
        }
        match &self.video_time {
            None => {
                self.playback.is_none()
                    && crate::web::address(&self.target).is_ok_and(|url| url == self.target)
            }
            Some(fragment) => {
                SearchPosition::valid_path(&self.target)
                    && Self::local_kind(&self.target)
                        .is_some_and(|kind| kind != LocalMedia::Picture || fragment.is_empty())
                    && fragment.len() <= 64
                    && MediaTime::parse(&format!("video{fragment}")).is_ok_and(|t| {
                        t.fragment() == *fragment
                            && self.playback.is_none_or(|state| {
                                Self::local_kind(&self.target) == Some(LocalMedia::Video)
                                    && state.valid(t)
                            })
                    })
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SidebarAnchor {
    pub first: String,
    pub clipped: u16,
    pub vertical: bool,
    pub active: Option<String>,
}

impl SidebarAnchor {
    fn valid(&self, header: &str) -> bool {
        let keys = match header {
            "navigation" => SidebarTabs::NAVIGATION,
            "inspector" | "docked" => SidebarTabs::INSPECTOR,
            _ => return false,
        };
        (!self.vertical || header == "inspector")
            && self.clipped <= 4096
            && keys.contains(&self.first.as_str())
            && self.active.as_deref().is_none_or(|key| keys.contains(&key))
    }
}

pub type SidebarPositions = BTreeMap<String, SidebarAnchor>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SidebarTabs {
    pub navigation: Vec<String>,
    pub inspector: Vec<String>,
    pub docked: BTreeSet<String>,
}

impl SidebarTabs {
    pub const NAVIGATION: &'static [&'static str] = &["files", "search", "bookmarks"];
    pub const INSPECTOR: &'static [&'static str] = &[
        "properties",
        "outline",
        "backlinks",
        "outgoing",
        "mentions",
        "tags",
        "footnotes",
        "history",
    ];

    fn valid(&self) -> bool {
        let valid_order = |keys: &[String], allowed: &[&str]| {
            keys.len() <= allowed.len()
                && keys
                    .iter()
                    .enumerate()
                    .all(|(i, key)| allowed.contains(&key.as_str()) && !keys[..i].contains(key))
        };
        valid_order(&self.navigation, Self::NAVIGATION)
            && valid_order(&self.inspector, Self::INSPECTOR)
            && self
                .docked
                .iter()
                .all(|key| Self::INSPECTOR.contains(&key.as_str()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub struct RibbonPosition {
    pub anchor: Option<String>,
    pub inset: u16,
    pub scroll_y: u32,
    pub bottom: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayoutRibbon {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<RibbonPosition>,
    pub shown: bool,
    pub order: Vec<String>,
    pub hidden: BTreeSet<String>,
}

impl LayoutRibbon {
    fn valid(&self) -> bool {
        self.order.len() <= 256
            && self.hidden.len() <= self.order.len()
            && self.order.iter().enumerate().all(|(i, id)| {
                !id.is_empty()
                    && id.len() <= 128
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                    && !self.order[..i].contains(id)
            })
            && self.hidden.iter().all(|id| self.order.contains(id))
            && self.position.as_ref().is_none_or(|p| {
                p.scroll_y <= 16_777_216
                    && p.inset <= 4096
                    && p.anchor
                        .as_ref()
                        .is_none_or(|id| self.order.contains(id) && !self.hidden.contains(id))
            })
    }
}

/// Tab anchor, independent of display scale and drop gaps.
/// Positions are zero based. The clipped fraction is in thousandths.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StripPosition {
    #[serde(default)]
    pub stacked: bool,
    pub count: usize,
    pub active: usize,
    pub first: usize,
    pub clipped: u16,
    pub active_visible: bool,
}

impl StripPosition {
    fn valid(self) -> bool {
        (2..=100_000).contains(&self.count)
            && self.first < self.count
            && self.active < self.count
            && self.clipped < 1000
            && (!self.stacked
                || (self.first <= self.active && self.clipped == 0 && self.active_visible))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    /// Main, secondary, then branches in storage order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub group_strips: BTreeMap<usize, StripPosition>,
    /// Leader index in tabs, or tabs.len() + index in blank_windows.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub window_strips: BTreeMap<usize, StripPosition>,
    /// Same owner keys as window_strips. Only positions of tabs in that window.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub window_navigation: BTreeMap<usize, WindowNavigation>,
    /// Zero for the main window, otherwise window_strips key plus one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sidebar_positions: BTreeMap<usize, SidebarPositions>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<PageState>,
    /// 0 is the main pane, 1 the secondary pane, then branches in storage order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub group_reading_searches: BTreeMap<usize, ReadingSearch>,
    /// Keyed by the selected detached tab's index in tabs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub window_reading_searches: BTreeMap<usize, ReadingSearch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<GroupGrid>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub file_windows: BTreeMap<String, Placement>,
    /// Strip slot, in the same order as group file pins. Only needed for
    /// repeated Canvas, Bases and PDF views. Keep the original serialized field name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub canvas_window_groups: BTreeMap<String, usize>,
    /// Further detached strips for a path whose first window is in file_windows.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra_file_windows: BTreeMap<String, Vec<(usize, Placement)>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub media_windows: BTreeMap<String, MediaWindowState>,
    /// File paths in strip order, paired with the number of preceding Markdown and pathless tabs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_slots: Vec<(String, usize)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blank_windows: Vec<BlankWindow>,
    /// Pathless tabs keyed by the selected note's index for each detached window.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub window_blanks: BTreeMap<usize, Vec<bool>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub window_slots: BTreeMap<usize, EmptySlots>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub window_stacked: BTreeSet<usize>,
    /// Selected canonical tab index -> pathless slot -> linked note and position.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub window_mirrors: BTreeMap<usize, BTreeMap<usize, Visit>>,
    /// Same leader index as window_mirrors. Pathless windows carry their own panel.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub window_panels: BTreeMap<usize, WindowPanel>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub window_searches: BTreeMap<usize, WindowSearch>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub window_quick_tabs: BTreeMap<usize, BTreeMap<usize, QuickTab>>,
    /// 0 is the active group, 1 the secondary group, then grid branches in order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub group_quick_tabs: BTreeMap<usize, BTreeMap<usize, QuickTab>>,
    /// Pinned Canvas, Bases and PDF tabs, indexed like group_quick_tabs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub group_file_pins: BTreeMap<usize, BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "MainPanel::empty")]
    pub main_panel: MainPanel,
    /// Closed editor sources still displayed by one or more mirrors. No note text.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mirror_sources: BTreeMap<String, String>,
    /// Independent main-window position while the writer occupies a linked tab.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub main_positions: BTreeMap<usize, Visit>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub window_pins: BTreeMap<usize, bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub main_mirrors: BTreeMap<usize, Visit>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub secondary_mirrors: BTreeMap<usize, Visit>,
    /// Indices refer to GroupGrid.branches, independent of physical pane order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub branch_mirrors: BTreeMap<usize, BTreeMap<usize, Visit>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub right_tab: Option<RightTab>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_pin: Option<String>,
    /// Older snapshots used link_pin for both panels, including when unpinned.
    #[serde(default)]
    pub separate_outgoing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outgoing_pin: Option<String>,
    /// One in-document panel shared by all main-window views of the same note.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub document_footers: BTreeMap<String, DocumentFooter>,
    /// Backlink tabs in activation order. The last target is visible.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_backlinks: Vec<String>,
    /// Per-note width in logical pixels and heights in thousandths of the parent.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub linked_sizes: BTreeMap<String, LinkedSizes>,
    /// Group slots for docked backlink tabs. Unlisted tabs use the right column.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub linked_slots: BTreeMap<String, usize>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub linked_windows: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footnote_pin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline_pin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub property_pin: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pdfs: Vec<PdfState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boards: Vec<BoardState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bases: Vec<BaseState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<Placement>,
    #[serde(default)]
    pub stacked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<Split>,
    pub graph: Option<GraphState>,
    /// One-based visual group of a background graph. The foreground
    /// graph always belongs to the layout's selected group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph_group: Option<usize>,
    /// Zero-based insertion point for the primary graph in the tab list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph_slot: Option<usize>,
    /// One-based visual group and state for each additional parked graph.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_graphs: Vec<(usize, GraphState)>,
    /// Graphs selected in unfocused panes. Zero denotes the primary graph,
    /// positive numbers identify one-based entries of extra_graphs.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub peer_graphs: BTreeSet<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub graph_windows: Vec<GraphWindowState>,
    /// One active flag per pathless tab. These are never note paths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub empty_tabs: Vec<bool>,
    #[serde(default, skip_serializing_if = "EmptySlots::is_empty")]
    pub empty_slots: EmptySlots,
    pub tabs: Vec<View>,
    pub active: usize,
    pub reading: bool,
    pub left: bool,
    pub right: bool,
    /// Logical navigation and inspector widths, independent of physical side.
    pub widths: [u16; 2],
    /// Older sessions inherit the current vault preference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swapped_sidebars: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_tabs: Option<SidebarTabs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ribbon: Option<LayoutRibbon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub navigation_percent: Option<u8>,
    pub bookmarks: bool,
    pub history: bool,
    pub backlinks: bool,
    pub query: String,
    // Legacy layouts inferred the pane from the query and keyboard focus.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_open: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_search: Option<MainSearch>,
    pub case_sensitive: bool,
    pub search_focus: bool,
    pub collapsed: BTreeSet<String>,
    pub back: Vec<Visit>,
    pub ahead: Vec<Visit>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RightTab {
    Properties,
    Outline,
    Backlinks,
    Outgoing,
    Mentions,
    Tags,
    Footnotes,
    History,
}

impl RightTab {
    pub fn pin_group(self) -> Option<Self> {
        match self {
            Self::Tags => None,
            Self::Mentions => Some(Self::Backlinks),
            other => Some(other),
        }
    }
}

impl Layout {
    pub fn outgoing_target(&self) -> Option<&String> {
        if self.separate_outgoing {
            self.outgoing_pin.as_ref()
        } else {
            self.link_pin.as_ref()
        }
    }

    pub fn file_window_slots(&self) -> impl Iterator<Item = (&String, Option<usize>, &Placement)> {
        self.file_windows.iter().flat_map(|(path, pos)| {
            std::iter::once((path, self.canvas_window_groups.get(path).copied(), pos)).chain(
                self.extra_file_windows
                    .get(path)
                    .into_iter()
                    .flatten()
                    .map(move |(slot, pos)| (path, Some(*slot), pos)),
            )
        })
    }

    pub fn detached_file_slot(&self, path: &str, slot: usize) -> bool {
        self.file_windows.contains_key(path)
            && (self.canvas_window_groups.get(path).copied().unwrap_or(0) == slot
                || self
                    .extra_file_windows
                    .get(path)
                    .is_some_and(|views| views.iter().any(|(i, _)| *i == slot)))
    }

    /// One-based visual number, shared by graph tabs and saved web pages.
    pub fn active_group(&self) -> usize {
        self.visual_group(0)
    }

    /// Convert a stored strip index (focused, secondary, branches) to a one-based pane number.
    pub fn visual_group(&self, slot: usize) -> usize {
        let role = if slot < 2 && self.split.as_ref().is_some_and(|s| s.second_active) {
            1 - slot
        } else {
            slot
        };
        self.grid
            .as_ref()
            .and_then(|grid| {
                GroupGrid::visual_slots(&grid.branches)
                    .into_iter()
                    .position(|slot| grid.order.get(slot) == Some(&role))
            })
            .unwrap_or(role)
            + 1
    }

    pub fn has_foreground_page(&self) -> bool {
        let group = self.active_group();
        self.pages.iter().any(|p| p.selected && p.group == group)
    }

    pub fn shows_search(&self) -> bool {
        self.search_open
            .unwrap_or(self.search_focus || !self.query.is_empty())
    }
}
fn zero_scroll(value: &[u16; 2]) -> bool {
    *value == [0; 2]
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            grid: None,
            window: None,
            right_tab: None,
            link_pin: None,
            separate_outgoing: true,
            outgoing_pin: None,
            linked_backlinks: Vec::new(),
            linked_sizes: BTreeMap::new(),
            document_footers: BTreeMap::new(),
            linked_slots: BTreeMap::new(),
            linked_windows: BTreeMap::new(),
            footnote_pin: None,
            outline_pin: None,
            property_pin: None,
            stacked: false,
            split: None,
            boards: vec![],
            pdfs: vec![],
            bases: vec![],
            graph: None,
            pages: Vec::new(),
            graph_group: None,
            graph_slot: None,
            extra_graphs: Vec::new(),
            peer_graphs: BTreeSet::new(),
            graph_windows: Vec::new(),
            empty_tabs: vec![],
            empty_slots: Default::default(),
            file_slots: Vec::new(),
            file_windows: BTreeMap::new(),
            canvas_window_groups: BTreeMap::new(),
            extra_file_windows: BTreeMap::new(),
            media_windows: BTreeMap::new(),
            blank_windows: Vec::new(),
            window_blanks: Default::default(),
            window_slots: Default::default(),
            window_stacked: Default::default(),
            window_mirrors: Default::default(),
            window_panels: Default::default(),
            group_strips: Default::default(),
            window_strips: Default::default(),
            window_navigation: Default::default(),
            sidebar_positions: Default::default(),
            group_reading_searches: Default::default(),
            window_reading_searches: Default::default(),
            window_searches: Default::default(),
            window_quick_tabs: Default::default(),
            group_quick_tabs: Default::default(),
            group_file_pins: Default::default(),
            main_panel: Default::default(),
            mirror_sources: Default::default(),
            window_pins: Default::default(),
            main_mirrors: Default::default(),
            secondary_mirrors: Default::default(),
            branch_mirrors: Default::default(),
            main_positions: Default::default(),
            tabs: vec![],
            active: 0,
            reading: false,
            left: true,
            right: true,
            widths: [235, 224],
            swapped_sidebars: None,
            sidebar_tabs: None,
            ribbon: None,
            navigation_percent: None,
            bookmarks: false,
            history: false,
            backlinks: false,
            query: String::new(),
            search_open: None,
            main_search: None,
            case_sensitive: false,
            search_focus: false,
            collapsed: Default::default(),
            back: vec![],
            ahead: vec![],
        }
    }
}
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layouts {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<String>,
    pub last: Option<Layout>,
    pub named: BTreeMap<String, Layout>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shortcuts: BTreeMap<String, Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub command_ids: BTreeMap<String, String>,
}
/// Older profiles contain plain paths. A position is only meaningful for
/// the exact note revision that was visible when leaving it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Visit {
    Path(String),
    At(Box<View>),
    /// A specific read-only tab, even if other tabs show the same path.
    Linked {
        linked: u64,
        view: Box<View>,
    },
}

impl From<&str> for Visit {
    fn from(path: &str) -> Self {
        Self::Path(path.into())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowNavigation {
    pub back: Vec<Visit>,
    pub forward: Vec<Visit>,
}
impl WindowNavigation {
    pub const MAX: usize = 100;
    pub fn is_empty(&self) -> bool {
        self.back.is_empty() && self.forward.is_empty()
    }
}
impl Layout {
    pub fn window_visit_allowed(&self, key: usize, visit: &Visit) -> bool {
        if !visit.valid() {
            return false;
        }
        let mirrors = if let Some(i) = key.checked_sub(self.tabs.len()) {
            let Some(blank) = self.blank_windows.get(i) else {
                return false;
            };
            Some(&blank.mirrors)
        } else {
            if !self
                .tabs
                .get(key)
                .is_some_and(|t| t.detached && t.window_tab.unwrap_or(key) == key)
            {
                return false;
            }
            self.window_mirrors.get(&key)
        };
        match visit {
            Visit::Path(_) => false,
            Visit::At(view) => {
                key < self.tabs.len()
                    && self.tabs.iter().enumerate().any(|(i, t)| {
                        t.detached && t.window_tab.unwrap_or(i) == key && t.path == view.path
                    })
            }
            Visit::Linked { linked, view } => mirrors.is_some_and(|map| {
                map.values()
                    .filter(|v| {
                        matches!(v,Visit::Linked{linked:id,view:target}
                    if id == linked && target.path == view.path)
                    })
                    .count()
                    == 1
            }),
        }
    }
}

impl Visit {
    pub fn path(&self) -> &str {
        match self {
            Self::Path(p) => p,
            Self::At(v) | Self::Linked { view: v, .. } => &v.path,
        }
    }
    pub fn path_mut(&mut self) -> &mut String {
        match self {
            Self::Path(p) => p,
            Self::At(v) | Self::Linked { view: v, .. } => &mut v.path,
        }
    }
    fn valid(&self) -> bool {
        note_path(self.path())
            && match self {
                Self::Path(_) => true,
                Self::Linked { linked, view }
                    if *linked == 0
                        || view.reading != Some(false)
                        || view.reading_anchor.is_some()
                        || view.reading_y != 0 =>
                {
                    false
                }
                Self::At(v) | Self::Linked { view: v, .. } => {
                    !v.revision.is_empty()
                        && v.outline.is_none()
                        && v.window.is_none()
                        && !v.detached
                        && v.window_tab.is_none()
                        && v.window_order.is_none()
                        && v.valid_selection()
                        && v.detached_reading.is_none()
                        && v.reading_folds.as_ref().is_none_or(ReadingFolds::valid)
                        && v.editor_folds.as_ref().is_none_or(EditorFolds::valid)
                        && v.valid_scroll()
                }
            }
    }
}

fn note_path(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".md")
        && !path.contains(['\\', ':', '\0'])
        && path
            .split('/')
            .all(|c| !c.is_empty() && !c.starts_with('.'))
}
impl Layouts {
    pub fn ensure_command_id(&mut self, name: &str) -> Result<String> {
        if !self.named.contains_key(name) {
            return Err("Раскладка больше не существует".into());
        }
        Ok(self
            .command_ids
            .entry(name.to_owned())
            .or_insert_with(|| format!("layout:{:032x}", fastrand::u128(..)))
            .clone())
    }

    pub fn available_name(&self, input: &str, except: Option<&str>) -> Result<String> {
        self.available_name_in(input, except, crate::UiLanguage::Ru)
    }

    pub fn available_name_in(
        &self,
        input: &str,
        except: Option<&str>,
        lang: crate::UiLanguage,
    ) -> Result<String> {
        let name = input.trim();
        if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
            return Err(lang
                .text(
                    "Название должно содержать от 1 до 80 символов",
                    "Use 1 to 80 characters without control characters",
                )
                .into());
        }
        let folded = name.to_lowercase();
        if self
            .named
            .keys()
            .any(|key| Some(key.as_str()) != except && key.trim().to_lowercase() == folded)
        {
            return Err(lang
                .text(
                    "Название уже занято",
                    "This workspace name is already in use",
                )
                .into());
        }
        Ok(name.to_owned())
    }

    pub fn copy_name(&self, source: &str) -> String {
        self.copy_name_in(source, crate::UiLanguage::Ru)
    }

    pub fn copy_name_in(&self, source: &str, lang: crate::UiLanguage) -> String {
        let copy = lang.text("копия", "copy");
        let used: BTreeSet<_> = self.named.keys().map(|s| s.trim().to_lowercase()).collect();
        for n in 1..=used.len() + 1 {
            let suffix = if n == 1 {
                format!(" · {copy}")
            } else {
                format!(" · {copy} {n}")
            };
            let prefix: String = source.chars().take(80 - suffix.chars().count()).collect();
            let candidate = format!("{}{suffix}", prefix.trim_end());
            if !used.contains(&candidate.to_lowercase()) {
                return candidate;
            }
        }
        String::new()
    }

    pub fn validate(&self) -> Result<()> {
        if self.recent.len() > 50
            || self.recent.iter().any(|s| {
                s.contains(['\\', ':', '\0'])
                    || s.split('/').any(|p| p.is_empty() || p.starts_with('.'))
            })
        {
            return Err("Недопустимый путь в недавних документах".into());
        }
        for name in self.named.keys() {
            if name.trim().is_empty()
                || name.chars().count() > 80
                || name.chars().any(char::is_control)
            {
                return Err("Название должно содержать от 1 до 80 символов".into());
            }
        }
        let mut ids = BTreeSet::new();
        for (name, id) in &self.command_ids {
            if !self.named.contains_key(name)
                || !id
                    .strip_prefix("layout:")
                    .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                || !ids.insert(id)
            {
                return Err("Недопустимый идентификатор команды раскладки".into());
            }
        }
        let mut assigned = BTreeSet::new();
        for (name, keys) in &self.shortcuts {
            if !self.named.contains_key(name)
                || keys.is_empty()
                || keys.iter().any(|key| {
                    key.trim().is_empty()
                        || key.chars().any(char::is_control)
                        || !assigned.insert(key)
                })
            {
                return Err("Недопустимые сочетания клавиш для раскладок".into());
            }
        }
        for layout in self.last.iter().chain(self.named.values()) {
            let mut paths = BTreeSet::new();
            let mut positions = BTreeSet::new();
            let mut active = layout.graph.as_ref().is_some_and(|g| g.active);
            let notes = layout
                .split
                .as_ref()
                .map_or(layout.tabs.len(), |s| s.current.len());
            if !layout.empty_slots.valid(layout.empty_tabs.len(), notes) {
                return Err("Недопустимый порядок пустых вкладок".into());
            }
            for &selected in &layout.empty_tabs {
                if active && selected {
                    return Err("Несколько активных вкладок".into());
                }
                active |= selected;
            }
            let mut boards = BTreeSet::new();
            for state in &layout.boards {
                let p = &state.path;
                if !p.to_ascii_lowercase().ends_with(".canvas")
                    || p.contains(['\\', ':', '\0'])
                    || p.split('/').any(|c| c.is_empty() || c.starts_with('.'))
                    || !boards.insert(p)
                    || !state.valid_view()
                    || (active && state.active)
                {
                    return Err("Недопустимая вкладка холста".into());
                }
                active |= state.active;
            }
            for state in &layout.bases {
                let p = &state.path;
                if !p.to_ascii_lowercase().ends_with(".base")
                    || p.contains(['\\', ':', '\0'])
                    || p.split('/').any(|c| c.is_empty() || c.starts_with('.'))
                    || !boards.insert(p)
                    || !state.valid_view()
                    || (active && state.active)
                {
                    return Err("Недопустимая вкладка базы".into());
                }
                active |= state.active;
            }
            for state in &layout.pdfs {
                let p = &state.path;
                if !p.to_ascii_lowercase().ends_with(".pdf")
                    || p.contains(['\\', ':', '\0'])
                    || p.split('/').any(|c| c.is_empty() || c.starts_with('.'))
                    || !boards.insert(p)
                    || !state.valid_view()
                    || (active && state.active)
                {
                    return Err("Недопустимая вкладка PDF".into());
                }
                active |= state.active;
            }
            if layout
                .file_windows
                .iter()
                .any(|(path, pos)| !boards.contains(path) || !pos.valid())
            {
                return Err("Недопустимое окно вложения".into());
            }
            for (path, views) in &layout.extra_file_windows {
                let Some(&first) = layout.canvas_window_groups.get(path) else {
                    return Err("Нет первого окна документа".into());
                };
                let mut used = BTreeSet::from([first]);
                if views.is_empty()
                    || views.len() > 1 + layout.grid.as_ref().map_or(0, |g| g.branches.len())
                    || views
                        .iter()
                        .any(|(slot, window)| !used.insert(*slot) || !window.valid())
                {
                    return Err(
                        "Повторная группа или недопустимое размещение окна документа".into(),
                    );
                }
            }
            for (path, group) in layout
                .canvas_window_groups
                .iter()
                .map(|(p, g)| (p, *g))
                .chain(
                    layout
                        .extra_file_windows
                        .iter()
                        .flat_map(|(path, views)| views.iter().map(move |(i, _)| (path, *i))),
                )
            {
                let present = match group {
                    0 => layout.file_slots.iter().any(|(p, _)| p == path),
                    1 => layout
                        .split
                        .as_ref()
                        .is_some_and(|s| s.file_slots.iter().any(|(p, _)| p == path)),
                    i => layout
                        .grid
                        .as_ref()
                        .and_then(|g| g.branches.get(i - 2))
                        .is_some_and(|(_, s)| s.file_slots.iter().any(|(p, _)| p == path)),
                };
                if !present
                    || !layout.file_windows.contains_key(path)
                    || !(layout.boards.iter().any(|v| v.path == *path)
                        || layout.bases.iter().any(|v| v.path == *path)
                        || layout.pdfs.iter().any(|v| v.path == *path))
                {
                    return Err("Недопустимая группа окна документа".into());
                }
            }
            if layout
                .media_windows
                .iter()
                .any(|(path, state)| !state.valid(path))
            {
                return Err(
                    "Недопустимый путь, положение, масштаб или фрагмент окна изображения или аудио"
                        .into(),
                );
            }
            if !layout.file_slots.is_sorted_by_key(|(_, pos)| *pos)
                || layout.file_slots.iter().any(|(path, pos)| {
                    *pos > notes + layout.empty_tabs.len() || !boards.remove(path)
                })
            {
                return Err("Недопустимый порядок вкладок файлов".into());
            }
            if let Some(split) = &layout.split {
                let inactive = split
                    .file_slots
                    .iter()
                    .map(|(p, _)| p)
                    .collect::<BTreeSet<_>>();
                let mut shared = BTreeSet::new();
                for view in &split.shared {
                    let path = view.path();
                    if !shared.insert(path)
                        || !inactive.contains(&path.to_owned())
                        || !layout.file_slots.iter().any(|(p, _)| p == path)
                        || !view.valid(layout)
                    {
                        return Err("Недопустимый второй вид вложения".into());
                    }
                }
                if inactive.len() != split.file_slots.len()
                    || split
                        .selected_file
                        .as_ref()
                        .is_some_and(|p| !inactive.contains(p) || split.empty_tabs.contains(&true))
                    || !split.file_slots.is_sorted_by_key(|(_, pos)| *pos)
                    || split.file_slots.iter().any(|(path, pos)| {
                        *pos > split.other.len() + split.empty_tabs.len()
                            || (!shared.contains(path.as_str()) && !boards.remove(path))
                    })
                    || layout.boards.iter().any(|t| {
                        t.active && inactive.contains(&t.path) && !shared.contains(t.path.as_str())
                    })
                    || layout.bases.iter().any(|t| {
                        t.active && inactive.contains(&t.path) && !shared.contains(t.path.as_str())
                    })
                    || layout.pdfs.iter().any(|t| {
                        t.active && inactive.contains(&t.path) && !shared.contains(t.path.as_str())
                    })
                {
                    return Err("Недопустимые вкладки файлов соседней группы".into());
                }
            }
            if layout
                .window_pins
                .keys()
                .any(|&i| !layout.tabs.get(i).is_some_and(|t| t.detached))
            {
                return Err("Недопустимое закрепление вкладки отдельного окна".into());
            }
            if layout.main_positions.iter().any(|(&index, visit)| {
                let Some(tab) = layout.tabs.get(index) else {
                    return true;
                };
                !tab.detached
                    || !visit.valid()
                    || visit.path() != tab.path
                    || matches!(visit, Visit::Linked { .. })
                    || matches!(visit, Visit::At(view) if view.revision != tab.revision)
            }) {
                return Err("Недопустимая позиция главного окна для связанной вкладки".into());
            }
            let mut sources: BTreeMap<_, _> = layout
                .tabs
                .iter()
                .map(|t| (t.path.as_str(), t.revision.as_str()))
                .collect();
            let referenced: BTreeSet<_> = layout
                .window_mirrors
                .values()
                .chain(layout.blank_windows.iter().map(|w| &w.mirrors))
                .chain([&layout.main_mirrors, &layout.secondary_mirrors])
                .chain(layout.branch_mirrors.values())
                .flat_map(|slots| slots.values().map(Visit::path))
                .collect();
            for (path, revision) in &layout.mirror_sources {
                if !note_path(path)
                    || revision.is_empty()
                    || !referenced.contains(path.as_str())
                    || sources.insert(path.as_str(), revision.as_str()).is_some()
                {
                    return Err("Недопустимый источник связанного вида".into());
                }
            }
            let valid_quick =
                |quick: &BTreeMap<usize, QuickTab>,
                 slots: usize,
                 mirrors: Option<&BTreeMap<usize, Visit>>| {
                    quick.iter().all(|(i, q)| {
                        *i < slots && q.valid() && !mirrors.is_some_and(|m| m.contains_key(i))
                    })
                };
            for (&group, position) in &layout.group_strips {
                let stacked = match group {
                    0 => Some(layout.stacked),
                    1 => layout.split.as_ref().map(|p| p.stacked),
                    i => layout
                        .grid
                        .as_ref()
                        .and_then(|g| g.branches.get(i - 2))
                        .map(|(_, p)| p.stacked),
                };
                if stacked != Some(position.stacked) || !position.valid() {
                    return Err("Недопустимая позиция полосы вкладок группы".into());
                }
            }
            for (&owner, positions) in &layout.sidebar_positions {
                let present = match owner.checked_sub(1) {
                    None => true,
                    Some(i) if i >= layout.tabs.len() => {
                        i - layout.tabs.len() < layout.blank_windows.len()
                    }
                    Some(i) => layout.tabs[i].detached && layout.tabs[i].window_tab == Some(i),
                };
                if !present
                    || positions.is_empty()
                    || positions.iter().any(|(name, p)| !p.valid(name))
                {
                    return Err("Недопустимая позиция вкладок боковой панели".into());
                }
            }
            for (&key, history) in &layout.window_navigation {
                if history.is_empty()
                    || history.back.len().saturating_add(history.forward.len())
                        > WindowNavigation::MAX
                    || history
                        .back
                        .iter()
                        .chain(&history.forward)
                        .any(|visit| !layout.window_visit_allowed(key, visit))
                {
                    return Err("Недопустимая история переходов отдельного окна".into());
                }
            }
            for (&key, position) in &layout.window_strips {
                let stacked = if let Some(i) = key.checked_sub(layout.tabs.len()) {
                    layout.blank_windows.get(i).map(|p| p.stacked)
                } else {
                    layout
                        .tabs
                        .get(key)
                        .filter(|t| t.detached && t.window_tab == Some(key))
                        .map(|_| layout.window_stacked.contains(&key))
                };
                if stacked != Some(position.stacked) || !position.valid() {
                    return Err("Недопустимая позиция полосы вкладок окна".into());
                }
            }
            for (&group, search) in &layout.group_reading_searches {
                let present = match group {
                    0 => layout.tabs.get(layout.active).is_some(),
                    1 => layout.split.as_ref().is_some_and(|p| p.reading),
                    i => layout
                        .grid
                        .as_ref()
                        .and_then(|g| g.branches.get(i - 2))
                        .is_some_and(|(_, p)| p.reading),
                };
                if !present || !search.valid() {
                    return Err("Недопустимый поиск в группе чтения".into());
                }
            }
            for (&index, search) in &layout.window_reading_searches {
                if !search.valid()
                    || !layout
                        .tabs
                        .get(index)
                        .is_some_and(|t| t.detached && t.window_tab.unwrap_or(index) == index)
                {
                    return Err("Недопустимый поиск в окне чтения".into());
                }
            }
            for (&group, pins) in &layout.group_file_pins {
                let slots = match group {
                    0 => Some(&layout.file_slots),
                    1 => layout.split.as_ref().map(|s| &s.file_slots),
                    i => layout
                        .grid
                        .as_ref()
                        .and_then(|g| g.branches.get(i - 2))
                        .map(|(_, s)| &s.file_slots),
                }
                .ok_or("Группа закреплённых файлов не найдена")?;
                if pins.is_empty()
                    || pins.len() > slots.len()
                    || slots.iter().filter(|(p, _)| pins.contains(p)).count() != pins.len()
                {
                    return Err("Закреплённый файл отсутствует в группе".into());
                }
            }
            for (&group, quick) in &layout.group_quick_tabs {
                let valid = match group {
                    0 => valid_quick(quick, layout.empty_tabs.len(), Some(&layout.main_mirrors)),
                    1 => layout.split.as_ref().is_some_and(|s| {
                        valid_quick(quick, s.empty_tabs.len(), Some(&layout.secondary_mirrors))
                    }),
                    i => layout
                        .grid
                        .as_ref()
                        .and_then(|grid| grid.branches.get(i - 2))
                        .is_some_and(|(_, pane)| {
                            valid_quick(
                                quick,
                                pane.empty_tabs.len(),
                                layout.branch_mirrors.get(&(i - 2)),
                            )
                        }),
                };
                if !valid {
                    return Err("Недопустимый запрос пустой вкладки группы".into());
                }
            }
            if layout.window_quick_tabs.iter().any(|(leader, quick)| {
                layout.window_blanks.get(leader).is_none_or(|tabs| {
                    !valid_quick(quick, tabs.len(), layout.window_mirrors.get(leader))
                })
            }) || layout
                .blank_windows
                .iter()
                .any(|w| !valid_quick(&w.quick_tabs, w.tabs.len(), Some(&w.mirrors)))
            {
                return Err("Недопустимый запрос пустой вкладки".into());
            }
            if !layout.main_panel.valid()
                || layout.window_searches.iter().any(|(&leader, search)| {
                    !layout
                        .tabs
                        .get(leader)
                        .is_some_and(|t| t.detached && t.window_tab == Some(leader))
                        || !search.valid()
                })
                || layout
                    .blank_windows
                    .iter()
                    .any(|w| w.search.as_ref().is_some_and(|s| !s.valid()))
            {
                return Err("Недопустимые параметры поиска или фильтров раскладки".into());
            }
            if layout.window_stacked.iter().any(|&leader| {
                !layout
                    .tabs
                    .get(leader)
                    .is_some_and(|t| t.detached && t.window_tab == Some(leader))
            }) {
                return Err("Недопустимая группа стопки вкладок окна".into());
            }
            if layout.window_panels.iter().any(|(&leader, panel)| {
                !layout
                    .tabs
                    .get(leader)
                    .is_some_and(|t| t.detached && t.window_tab == Some(leader))
                    || !panel.valid(&sources)
            }) || layout
                .blank_windows
                .iter()
                .any(|w| w.panel.as_ref().is_some_and(|panel| !panel.valid(&sources)))
            {
                return Err("Недопустимая боковая панель отдельного окна".into());
            }
            let mut mirror_ids = BTreeSet::new();
            let mut valid_mirrors = |mirrors: &BTreeMap<usize, Visit>, slots: usize| {
                mirrors.iter().all(|(&slot, visit)| {
                    slot < slots
                        && visit.valid()
                        && sources
                            .get(visit.path())
                            .is_some_and(|&revision| match visit {
                                Visit::Path(_) => true,
                                Visit::Linked { linked, .. } if !mirror_ids.insert(*linked) => {
                                    false
                                }
                                Visit::At(view) | Visit::Linked { view, .. } => {
                                    view.revision == revision
                                        && view.reading == Some(false)
                                        && view.reading_anchor.is_none()
                                        && view.reading_y == 0
                                }
                            })
                })
            };
            if !valid_mirrors(&layout.main_mirrors, layout.empty_tabs.len())
                || !valid_mirrors(
                    &layout.secondary_mirrors,
                    layout.split.as_ref().map_or(0, |s| s.empty_tabs.len()),
                )
                || layout.branch_mirrors.iter().any(|(&index, slots)| {
                    layout
                        .grid
                        .as_ref()
                        .and_then(|grid| grid.branches.get(index))
                        .is_none_or(|(_, pane)| !valid_mirrors(slots, pane.empty_tabs.len()))
                })
            {
                return Err("Недопустимый связанный вид в группе вкладок".into());
            }
            if layout.window_mirrors.iter().any(|(leader, mirrors)| {
                layout
                    .window_blanks
                    .get(leader)
                    .is_none_or(|slots| !valid_mirrors(mirrors, slots.len()))
            }) || layout
                .blank_windows
                .iter()
                .any(|w| !valid_mirrors(&w.mirrors, w.tabs.len()))
            {
                return Err("Недопустимый связанный вид заметки в отдельном окне".into());
            }
            if layout.window_slots.iter().any(|(&leader, slots)| {
                let notes = layout
                    .tabs
                    .iter()
                    .filter(|t| t.window_tab == Some(leader))
                    .count();
                layout
                    .window_blanks
                    .get(&leader)
                    .is_none_or(|b| !slots.valid(b.len(), notes))
            }) || layout.blank_windows.iter().any(|w| {
                w.window.as_ref().is_some_and(|p| !p.valid())
                    || w.tabs.iter().filter(|&&b| b).count() != 1
            }) || layout.window_blanks.iter().any(|(&leader, blanks)| {
                blanks.is_empty()
                    || blanks.iter().filter(|&&b| b).count() > 1
                    || layout
                        .tabs
                        .get(leader)
                        .is_none_or(|t| !t.detached || t.window_tab != Some(leader))
            }) {
                return Err("Недопустимые пустые вкладки отдельного окна".into());
            }
            for graph in layout
                .graph
                .iter()
                .chain(layout.extra_graphs.iter().map(|(_, g)| g))
                .chain(layout.graph_windows.iter().map(|g| &g.graph))
            {
                if let Some(slot) = graph.follow_editor.and_then(|id| id.checked_sub(1)) {
                    let valid = match layout.tabs.get(slot) {
                        Some(t) => t.detached && t.window_tab.unwrap_or(slot) == slot,
                        None => slot - layout.tabs.len() < layout.blank_windows.len(),
                    };
                    if !valid {
                        return Err("Не найдено окно редактора для локального графа".into());
                    }
                }
            }
            let groups = if layout.split.is_none() {
                1
            } else {
                layout.grid.as_ref().map_or(2, |g| g.order.len())
            };
            let mut selected_pages = BTreeSet::new();
            if layout.pages.len() > 64
                || layout.pages.iter().any(|page| {
                    !page.valid(groups) || (page.selected && !selected_pages.insert(page.group))
                })
            {
                return Err("Недопустимое состояние веб-вкладок или видео".into());
            }
            if layout
                .graph_slot
                .is_some_and(|i| i > layout.extra_graphs.len())
                || (!layout.extra_graphs.is_empty() && layout.graph.is_none())
                || layout.extra_graphs.iter().any(|(group, graph)| {
                    *group == 0 || *group > groups || graph.active || !graph.valid()
                })
            {
                return Err("Недопустимое состояние вкладок графа".into());
            }
            if active && selected_pages.contains(&layout.active_group()) {
                return Err("Несколько активных вкладок в основной группе".into());
            }
            let mut selected_groups = selected_pages;
            for &slot in &layout.peer_graphs {
                let owner = if slot == 0 {
                    layout.graph_group
                } else {
                    layout.extra_graphs.get(slot - 1).map(|(group, _)| *group)
                };
                if layout.split.is_none()
                    || !owner.is_some_and(|group| selected_groups.insert(group))
                {
                    return Err("Недопустимый выбор графа в соседней группе".into());
                }
            }
            if layout.graph_windows.iter().any(|item| {
                !item.graph.active
                    || !item.graph.valid()
                    || item.placement.as_ref().is_some_and(|p| !p.valid())
            }) {
                return Err("Недопустимое состояние отдельного окна графа".into());
            }
            if layout.graph_group.is_some_and(|group| {
                layout.split.is_none()
                    || layout.graph.as_ref().is_none_or(|g| g.active)
                    || group == 0
                    || group > layout.grid.as_ref().map_or(2, |g| g.order.len())
            }) {
                return Err("Недопустимая группа фоновой вкладки графа".into());
            }
            if layout.grid.as_ref().is_some_and(|g| !g.valid(layout)) {
                return Err("Недопустимая структура групп вкладок".into());
            }
            let mut linked = std::collections::HashSet::new();
            if !layout.document_footers.is_empty() {
                let paths: std::collections::HashSet<_> =
                    layout.tabs.iter().map(|t| t.path.as_str()).collect();
                if layout
                    .document_footers
                    .iter()
                    .any(|(path, footer)| !paths.contains(path.as_str()) || !footer.valid())
                {
                    return Err("Недопустимый блок обратных ссылок под заметкой".into());
                }
            }
            if layout.linked_backlinks.len() > layout.tabs.len()
                || layout.linked_backlinks.iter().any(|path| {
                    !linked.insert(path) || !layout.tabs.iter().any(|t| t.path == *path)
                })
                || layout
                    .linked_sizes
                    .iter()
                    .any(|(path, sizes)| !linked.contains(path) || !sizes.valid())
                || layout.linked_windows.iter().any(|(path, anchor)| {
                    !linked.contains(path)
                        || layout.linked_slots.contains_key(path)
                        || !layout.tabs.iter().any(|t| t.detached && t.path == *anchor)
                })
                || layout.linked_slots.iter().any(|(path, slot)| {
                    !linked.contains(path)
                        || layout.split.is_none()
                        || *slot >= layout.grid.as_ref().map_or(2, |g| g.order.len())
                })
                || (layout.search_focus && !layout.shows_search())
                || layout
                    .main_search
                    .as_ref()
                    .is_some_and(|s| layout.query.trim().is_empty() || !s.valid())
                || [
                    &layout.link_pin,
                    &layout.outgoing_pin,
                    &layout.outline_pin,
                    &layout.footnote_pin,
                    &layout.property_pin,
                ]
                .into_iter()
                .flatten()
                .any(|path| !sources.contains_key(path.as_str()))
                || layout.window.as_ref().is_some_and(|p| !p.valid())
                || layout.active >= layout.tabs.len().max(1)
                || layout.split.as_ref().is_some_and(|s| !s.valid(layout))
                || layout.graph.as_ref().is_some_and(|g| !g.valid())
                || layout
                    .navigation_percent
                    .is_some_and(|p| !(20..=80).contains(&p))
                || layout.ribbon.as_ref().is_some_and(|ribbon| !ribbon.valid())
                || layout
                    .sidebar_tabs
                    .as_ref()
                    .is_some_and(|tabs| !tabs.valid())
                || layout.widths.iter().any(|w| !(160..=600).contains(w))
                || layout.tabs.iter().any(|t| {
                    t.outline
                        .as_ref()
                        .is_some_and(|o| !o.valid() || t.revision.is_empty())
                        || t.window.as_ref().is_some_and(|p| !t.detached || !p.valid())
                        || t.window_order.is_some_and(|rank| {
                            t.window_tab.is_none()
                                || rank >= layout.tabs.len()
                                || !positions.insert((t.window_tab, rank))
                        })
                        || t.window_tab.is_some_and(|i| {
                            !t.detached
                                || layout.tabs.get(i).is_none_or(|leader| {
                                    !leader.detached
                                        || leader.window_tab != Some(i)
                                        || leader.window_order.is_some() != t.window_order.is_some()
                                        || leader.window != t.window
                                })
                        })
                        || !note_path(&t.path)
                        || !paths.insert(&t.path)
                        || t.detached_reading.as_ref().is_some_and(|r| {
                            !t.detached || r.y > 0 || r.folds.as_ref().is_some_and(|f| !f.valid())
                        })
                        || t.reading_folds.as_ref().is_some_and(|f| !f.valid())
                        || t.editor_folds.as_ref().is_some_and(|f| !f.valid())
                        || !t.valid_scroll()
                        || !t.valid_selection()
                })
                || layout.back.iter().chain(&layout.ahead).any(|s| !s.valid())
            {
                return Err("Недопустимая раскладка рабочего пространства".into());
            }
        }
        Ok(())
    }
}
impl Vault {
    /// Read only window placement for the first frame. Never persist a projection.
    pub(crate) fn saved_main_window(&self) -> Result<Option<Placement>> {
        #[derive(Deserialize, Default)]
        struct Summary {
            last: Option<Last>,
        }
        #[derive(Deserialize)]
        struct Last {
            window: Option<Placement>,
        }
        let summary: Summary = preferences::read(&self.state_dir("layouts", &self.root)?)?;
        Ok(summary.last.and_then(|l| l.window).filter(Placement::valid))
    }
    pub fn layouts(&self) -> Result<Layouts> {
        let layouts: Layouts = preferences::read(&self.state_dir("layouts", &self.root)?)?;
        layouts.validate()?;
        Ok(layouts)
    }
    pub fn save_layouts(&self, old: &Layouts, next: &Layouts) -> Result<()> {
        next.validate()?;
        preferences::store(&self.state_dir("layouts", &self.root)?, old, next)
    }
    pub fn contains_note(&self, path: &str) -> bool {
        self.paths.contains(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editor_window_pins_are_independent_with_legacy_fallback() {
        let sources = BTreeMap::from([("A.md", "one"), ("B.md", "two")]);
        let mut panel: WindowPanel = serde_json::from_value(serde_json::json!({
            "kind":"outgoing", "visible":true, "pin":"A.md",
            "filters":["","","",""], "backlinks":"", "show_filter":false
        }))
        .unwrap();
        assert!(panel.valid(&sources));
        assert_eq!(panel.target(RightTab::History).unwrap(), "A.md");
        assert!(panel.target(RightTab::Tags).is_none());
        panel.pins.insert(RightTab::Backlinks, "A.md".into());
        panel.pins.insert(RightTab::Outgoing, "B.md".into());
        assert!(!panel.valid(&sources));
        panel.pin = None;
        let mut saved: WindowPanel =
            serde_json::from_str(&serde_json::to_string(&panel).unwrap()).unwrap();
        assert!(saved.valid(&sources));
        assert_eq!(saved.target(RightTab::Outgoing).unwrap(), "B.md");
        assert_eq!(saved.target(RightTab::Mentions).unwrap(), "A.md");
        assert!(saved.target(RightTab::History).is_none());
        saved.pins.insert(RightTab::Mentions, "B.md".into());
        assert!(!saved.valid(&sources));
        saved.pins.remove(&RightTab::Mentions);
        saved.pins.insert(RightTab::History, "missing.md".into());
        assert!(!saved.valid(&sources));
    }

    #[test]
    fn audio_window_segments_are_optional_canonical_and_audio_only() {
        let mut state = MediaWindowState {
            window: Placement {
                display: None,
                offset: [0; 2],
                size: [720, 280],
                maximized: false,
            },
            zoom_milli: None,
            scroll: [0; 2],
            audio_segment: None,
            audio_position: None,
        };
        let legacy = serde_json::to_value(&state).unwrap();
        assert!(legacy.get("audio_segment").is_none());
        assert_eq!(
            serde_json::from_value::<MediaWindowState>(legacy).unwrap(),
            state
        );
        for fragment in ["", "#t=0.000", "#t=1.234", "#t=0.000,60.125"] {
            state.audio_segment = Some(fragment.to_owned());
            assert!(state.valid("Clips/Audio.wav"));
            assert!(!state.valid("Clips/Photo.png"));
            let copy: MediaWindowState =
                serde_json::from_value(serde_json::to_value(&state).unwrap()).unwrap();
            assert_eq!(copy.segment().unwrap().fragment(), fragment);
        }
        for bad in [
            "#t=4.000,3.000",
            "#t=1.00",
            "#t=1.000&token=x",
            "#page=2",
            "file:///track.wav",
        ] {
            state.audio_segment = Some(bad.to_owned());
            assert!(!state.valid("Clips/Audio.wav"));
        }
    }

    #[test]
    fn catalog_position_round_trip_and_limits() {
        let mut panel = MainPanel::default();
        let legacy = serde_json::to_value(&panel).unwrap();
        assert!(legacy.get("catalog_position").is_none());
        assert!(
            serde_json::from_value::<MainPanel>(legacy)
                .unwrap()
                .catalog_position
                .is_none()
        );
        panel.catalog_position = Some(CatalogPosition {
            page_start: 60,
            unused_limit: 120,
            scroll_y: 120,
            selected: Some(([1; 32], Some([2; 32]))),
            unused: None,
            expanded: Some(([1; 32], [3; 32])),
        });
        assert!(panel.valid());
        let json = serde_json::to_value(&panel).unwrap();
        assert_eq!(
            serde_json::from_value::<MainPanel>(json)
                .unwrap()
                .catalog_position,
            panel.catalog_position
        );
        panel.catalog_position.as_mut().unwrap().unused = Some([4; 32]);
        assert!(!panel.valid());
        let position = panel.catalog_position.as_mut().unwrap();
        position.selected = None;
        position.page_start = 0;
        assert!(position.valid());
        position.unused_limit = OutlineState::MAX_ROWS + 1;
        assert!(!position.valid());
        position.unused_limit = 60;
        position.scroll_y = OutlineState::MAX_SCROLL + 1;
        assert!(!position.valid());
    }

    #[test]
    fn view_accepts_legacy_scroll_and_preserves_a_media_fraction() {
        let legacy =
            r#"{"path":"A.md","revision":"rev","selections":[],"scroll":[0,-30],"pinned":false}"#;
        let mut view: View = serde_json::from_str(legacy).unwrap();
        assert_eq!(view.live_override, None);
        assert!(view.valid_scroll());
        assert!(!view.block_scroll);
        view.live_override = Some(false);
        view.block_scroll = true;
        assert!(!view.valid_scroll());
        view.scroll_anchor = Some((10, 10_000));
        assert!(!view.valid_scroll());
        view.scroll_anchor = Some((10, 9_999));
        assert!(view.valid_scroll());
        let saved = serde_json::to_string(&view).unwrap();
        assert_eq!(serde_json::from_str::<View>(&saved).unwrap(), view);
        view.set_text_anchor(Some((42, 0)));
        assert!(!view.block_scroll);
        assert!(
            serde_json::to_value(&view)
                .unwrap()
                .get("block_scroll")
                .is_none()
        );
    }

    #[test]
    fn table_corners_round_trip_and_require_one_nonempty_selection() {
        let legacy = r#"{"path":"A.md","revision":"rev","selections":[[1,8,true]],"scroll":[0,0],"pinned":false}"#;
        let mut view: View = serde_json::from_str(legacy).unwrap();
        assert_eq!(view.table_anchor_right, None);
        assert!(
            serde_json::to_value(&view)
                .unwrap()
                .get("table_anchor_right")
                .is_none()
        );
        for back in [false, true] {
            view.selections = vec![(1, 8, back)];
            view.table_anchor_right = Some(!back);
            assert!(view.valid_selection());
            assert_eq!(
                serde_json::from_value::<View>(serde_json::to_value(&view).unwrap()).unwrap(),
                view
            );
            view.selections.push((9, 10, false));
            assert!(!view.valid_selection());
            view.selections = vec![(1, 1, back)];
            assert!(!view.valid_selection());
        }
    }

    #[test]
    fn window_history_requires_its_own_tabs_and_survives_moves() {
        let mut layout = Layout::default();
        let legacy = serde_json::to_value(&layout).unwrap();
        assert!(legacy.get("window_navigation").is_none());
        assert_eq!(serde_json::from_value::<Layout>(legacy).unwrap(), layout);
        let mut tab: View = serde_json::from_str(r#"{"path":"A.md","revision":"rev","selections":[[1,2,true]],"scroll":[0,0],"pinned":false,"reading":false}"#).unwrap();
        let visit = Visit::At(Box::new(tab.clone()));
        let mirror = Visit::Linked {
            linked: 7,
            view: Box::new(tab.clone()),
        };
        tab.detached = true;
        layout.tabs.push(tab);
        assert!(layout.window_visit_allowed(0, &visit));
        assert!(!layout.window_visit_allowed(1, &visit));
        assert!(!layout.window_visit_allowed(0, &mirror));
        layout.window_navigation.insert(
            0,
            WindowNavigation {
                back: vec![visit.clone()],
                forward: vec![],
            },
        );
        let saved = Layouts {
            last: Some(layout),
            ..Default::default()
        };
        saved.validate().unwrap();
        let restored: Layouts =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(restored, saved);
        let moved = saved
            .relocated_paths(&[("A.md".into(), "B.md".into())])
            .unwrap()
            .unwrap();
        moved.validate().unwrap();
        assert_eq!(
            moved.last.as_ref().unwrap().window_navigation[&0].back[0].path(),
            "B.md"
        );
        let mut bad = saved.clone();
        bad.last
            .as_mut()
            .unwrap()
            .window_navigation
            .get_mut(&0)
            .unwrap()
            .forward = vec![visit; WindowNavigation::MAX];
        assert!(bad.validate().is_err());
        let mut layout = saved.last.unwrap();
        layout
            .window_mirrors
            .entry(0)
            .or_default()
            .insert(0, mirror.clone());
        assert!(layout.window_visit_allowed(0, &mirror));
        layout
            .window_mirrors
            .get_mut(&0)
            .unwrap()
            .insert(1, mirror.clone());
        assert!(!layout.window_visit_allowed(0, &mirror));
    }

    #[test]
    fn history_reads_paths_and_validates_revision_bound_positions() {
        let path: Visit = serde_json::from_str(r#""Путь.md""#).unwrap();
        assert_eq!(path.path(), "Путь.md");
        let visit:Visit=serde_json::from_str(r#"{"path":"Путь.md","revision":"rev","selections":[[1,3,true]],"scroll":[0,-50],"pinned":false,"reading":true,"reading_anchor":[8,4]}"#).unwrap();
        let mut layout = Layout::default();
        layout.back.push(path);
        layout.back.push(visit);
        let mut layouts = Layouts {
            last: Some(layout),
            ..Default::default()
        };
        layouts.validate().unwrap();
        assert_eq!(
            serde_json::from_str::<Layouts>(&serde_json::to_string(&layouts).unwrap()).unwrap(),
            layouts
        );
        for case in 0..5 {
            let mut bad = layouts.clone();
            let Visit::At(v) = &mut bad.last.as_mut().unwrap().back[1] else {
                unreachable!()
            };
            match case {
                0 => v.revision.clear(),
                1 => v.path = "../x.md".into(),
                2 => v.selections.push((7, 3, false)),
                3 => v.detached = true,
                _ => v.scroll_anchor = Some((0, 10000)),
            }
            assert!(bad.validate().is_err());
        }
        layouts.last.as_mut().unwrap().back.clear();
        layouts.validate().unwrap();
    }
    #[test]
    fn unsaved_visit_matches_only_its_exact_saved_bytes_and_path() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("А.md"), "\u{feff}текст\r\n").unwrap();
        std::fs::write(dir.path().join("Б.md"), "\u{feff}текст\r\n").unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let n = v.read("А.md").unwrap();
        let next = "текст\nновый 🧭\n";
        let rev = v.buffer_revision(&n, next).unwrap();
        assert_ne!(rev, n.rev);
        assert_ne!(
            rev,
            v.buffer_revision(&v.read("Б.md").unwrap(), next).unwrap()
        );
        assert_eq!(v.read("А.md").unwrap().rev, n.rev);
        assert_eq!(v.save("А.md", &n.rev, next).unwrap(), rev);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("А.md")).unwrap(),
            "\u{feff}текст\r\nновый 🧭\r\n"
        );
    }
    #[test]
    fn split_groups_allow_shared_notes_but_no_unknown_or_duplicate_tabs() {
        let d = tempfile::tempdir().unwrap();
        let v = Vault::open(d.path()).unwrap();
        let view = |name: &str| View {
            outline: None,
            window: None,
            detached: false,
            window_tab: None,
            window_order: None,
            path: name.into(),
            revision: "revision".into(),
            pinned: false,
            selections: vec![(0, 1, false)],
            live_override: None,
            table_anchor_right: None,
            scroll: (0, -21),
            detached_reading: None,
            reading_folds: None,
            editor_folds: None,
            scroll_anchor: None,
            block_scroll: false,
            reading_y: 0,
            reading_anchor: None,
            reading: None,
        };
        let mut state = Layouts::default();
        let mut layout = Layout {
            tabs: vec![view("А.md"), view("D/А.md")],
            ..Layout::default()
        };
        let old_json = serde_json::to_string(&layout).unwrap();
        assert!(!old_json.contains("split"));
        assert_eq!(serde_json::from_str::<Layout>(&old_json).unwrap(), layout);
        layout.split = Some(Split {
            shared: vec![],
            selected_file: None,
            file_slots: vec![],
            empty_tabs: vec![false, true],
            empty_slots: EmptySlots(vec![0, 1]),
            stacked: true,
            reading: true,
            ratio: 623,
            down: true,
            second_active: true,
            current: vec!["А.md".into()],
            other: vec![view("А.md"), view("D/А.md")],
            selected: "D/А.md".into(),
            back: vec!["А.md".into()],
            ahead: vec![],
        });
        let mut many = layout.clone();
        let mut pane = layout.split.clone().unwrap();
        pane.current.clear();
        many.grid = Some(GroupGrid {
            order: vec![0, 2, 1],
            branches: vec![(0, pane)],
        });
        state.last = Some(many.clone());
        state.validate().unwrap();
        assert_eq!(
            serde_json::from_str::<Layout>(&serde_json::to_string(&many).unwrap()).unwrap(),
            many
        );
        for case in 0..6 {
            let mut bad = many.clone();
            let g = bad.grid.as_mut().unwrap();
            match case {
                0 => g.order[0] = 1,
                1 => g.branches[0].0 = 2,
                2 => g.branches[0].1.ratio = 0,
                3 => g.branches[0].1.other[0].path = "Missing.md".into(),
                4 => g.branches[0].1.other[0].detached = true,
                _ => bad.split = None,
            }
            state.last = Some(bad);
            assert!(state.validate().is_err());
        }
        let mut legacy = serde_json::to_value(&layout).unwrap();
        legacy.as_object_mut().unwrap().remove("stacked");
        legacy["split"].as_object_mut().unwrap().remove("stacked");
        legacy["split"]
            .as_object_mut()
            .unwrap()
            .remove("empty_tabs");
        legacy["split"]
            .as_object_mut()
            .unwrap()
            .remove("empty_slots");
        let plain = serde_json::from_value::<Layout>(legacy.clone()).unwrap();
        assert!(plain.split.as_ref().unwrap().empty_tabs.is_empty());
        assert!(!plain.stacked && !plain.split.unwrap().stacked);
        legacy["split"].as_object_mut().unwrap().remove("ratio");
        legacy["split"].as_object_mut().unwrap().remove("reading");
        assert!(
            !serde_json::from_value::<Layout>(legacy.clone())
                .unwrap()
                .split
                .unwrap()
                .reading
        );
        assert_eq!(
            serde_json::from_value::<Layout>(legacy)
                .unwrap()
                .split
                .unwrap()
                .ratio,
            500
        );
        let mut pathless = layout.clone();
        pathless.tabs.clear();
        pathless.empty_tabs = vec![true];
        let split = pathless.split.as_mut().unwrap();
        split.current.clear();
        split.other.clear();
        split.empty_slots = EmptySlots::default();
        split.selected.clear();
        split.reading = false;
        state.last = Some(pathless.clone());
        state.validate().unwrap();
        assert_eq!(
            serde_json::from_slice::<Layouts>(&serde_json::to_vec(&state).unwrap()).unwrap(),
            state
        );
        for case in 0..5 {
            let mut bad = pathless.clone();
            let split = bad.split.as_mut().unwrap();
            match case {
                0 => bad.empty_tabs.clear(),
                1 => bad.empty_tabs.fill(false),
                2 => split.empty_tabs.fill(false),
                3 => split.selected = "Missing.md".into(),
                _ => split.reading = true,
            }
            state.last = Some(bad);
            assert!(state.validate().is_err());
        }
        let mut files = layout.clone();
        files.bases.push(BaseState {
            display: None,
            view_revision: None,
            view_name: None,
            position: None,
            path: "A.base".into(),
            view: 0,
            active: false,
        });
        files
            .split
            .as_mut()
            .unwrap()
            .file_slots
            .push(("A.base".into(), 1));
        files.split.as_mut().unwrap().selected_file = Some("A.base".into());
        state.last = Some(files.clone());
        assert!(state.validate().is_err());
        files.split.as_mut().unwrap().empty_tabs.fill(false);
        state.last = Some(files.clone());
        state.validate().unwrap();
        let mut numbered = files.clone();
        numbered.bases[0].view_revision = Some("1".repeat(64));
        state.last = Some(numbered.clone());
        state.validate().unwrap();
        numbered.bases[0].view_name = Some("duplicate".into());
        state.last = Some(numbered.clone());
        assert!(state.validate().is_err());
        numbered.bases[0].view_name = None;
        numbered.bases[0].view_revision = Some("not a revision".into());
        state.last = Some(numbered);
        assert!(state.validate().is_err());
        let mut dual = files.clone();
        dual.file_slots.push(("A.base".into(), 0));
        dual.split
            .as_mut()
            .unwrap()
            .shared
            .push(FileView::Base(dual.bases[0].clone()));
        state.last = Some(dual.clone());
        state.validate().unwrap();
        for case in 0..5 {
            let mut bad = dual.clone();
            let split = bad.split.as_mut().unwrap();
            match case {
                0 => bad.file_slots.clear(),
                1 => split.shared.push(split.shared[0].clone()),
                2 => split.file_slots.push(split.file_slots[0].clone()),
                3 => {
                    split.shared[0] = FileView::Board(BoardState {
                        selection: None,
                        path: "A.base".into(),
                        zoom: 1.,
                        pan: [0.; 2],
                        active: false,
                    })
                }
                _ => {
                    split.shared[0] = FileView::Base(BaseState {
                        view: 128,
                        ..bad.bases[0].clone()
                    })
                }
            }
            state.last = Some(bad);
            assert!(state.validate().is_err());
        }
        for case in 0..6 {
            let mut bad = files.clone();
            let slots = &mut bad.split.as_mut().unwrap().file_slots;
            match case {
                0 => slots[0].0 = "Missing.base".into(),
                1 => slots[0].1 = 5,
                2 => slots.push(slots[0].clone()),
                3 => bad.file_slots.push(slots[0].clone()),
                4 => bad.split.as_mut().unwrap().selected_file = Some("Missing.base".into()),
                _ => bad.bases[0].active = true,
            }
            state.last = Some(bad);
            assert!(state.validate().is_err());
        }
        let mut pair = pathless.clone();
        pair.empty_tabs.clear();
        pair.bases = vec![
            BaseState {
                display: None,
                view_revision: None,
                view_name: None,
                position: None,
                path: "A.base".into(),
                view: 0,
                active: true,
            },
            BaseState {
                display: None,
                view_revision: None,
                view_name: None,
                position: None,
                path: "B.base".into(),
                view: 0,
                active: false,
            },
        ];
        let split = pair.split.as_mut().unwrap();
        split.empty_tabs.clear();
        split.file_slots = vec![("B.base".into(), 0)];
        split.selected_file = Some("B.base".into());
        state.last = Some(pair.clone());
        state.validate().unwrap();
        for active in [true, false] {
            let mut bad = pair.clone();
            if active {
                bad.bases[0].active = false;
            } else {
                bad.split.as_mut().unwrap().selected_file = None;
            }
            state.last = Some(bad);
            assert!(state.validate().is_err());
        }
        layout.right_tab = Some(RightTab::Mentions);
        layout.link_pin = Some("unknown.md".into());
        state.last = Some(layout.clone());
        assert!(state.validate().is_err());
        layout.link_pin = Some("А.md".into());
        assert!(layout.outgoing_target().is_none());
        let mut legacy = serde_json::to_value(&layout).unwrap();
        legacy.as_object_mut().unwrap().remove("separate_outgoing");
        let legacy: Layout = serde_json::from_value(legacy).unwrap();
        assert_eq!(legacy.outgoing_target(), legacy.link_pin.as_ref());
        layout.outgoing_pin = Some("unknown.md".into());
        state.last = Some(layout.clone());
        assert!(state.validate().is_err());
        layout.outgoing_pin = None;
        for paths in [vec!["unknown.md"], vec!["А.md", "А.md"]] {
            layout.linked_backlinks = paths.into_iter().map(String::from).collect();
            state.last = Some(layout.clone());
            assert!(state.validate().is_err());
        }
        layout.linked_backlinks = vec!["А.md".into()];
        let mut footer = DocumentFooter::new(true);
        footer.height = 512;
        footer.options.folded = [true, false];
        footer.show_filter = true;
        footer.filter = "tag:#план".into();
        let legacy = serde_json::to_value(&footer).unwrap();
        assert!(legacy.get("position").is_none());
        assert_eq!(
            serde_json::from_value::<DocumentFooter>(legacy).unwrap(),
            footer
        );
        footer.position = Some(FooterPosition {
            excerpts: Default::default(),
            anchors: [
                Some("Источники/Доска.canvas".into()),
                Some("Текст.md".into()),
            ],
            exceptions: [BTreeSet::from(["Источники/А.md".into()]), BTreeSet::new()],
            scroll: 231,
        });
        layout
            .document_footers
            .insert("А.md".into(), footer.clone());
        state.last = Some(layout.clone());
        assert!(state.validate().is_ok());
        let round_trip: Layout =
            serde_json::from_slice(&serde_json::to_vec(&layout).unwrap()).unwrap();
        assert_eq!(round_trip.document_footers, layout.document_footers);
        let moved = state
            .relocated_paths(&[("Источники/".into(), "Архив/".into())])
            .unwrap()
            .unwrap();
        let saved = moved.last.as_ref().unwrap().document_footers["А.md"]
            .position
            .as_ref()
            .unwrap();
        assert_eq!(saved.anchors[0].as_deref(), Some("Архив/Доска.canvas"));
        assert!(saved.exceptions[0].contains("Архив/А.md"));
        for invalid in ["../A.md", "A.txt", "/A.md", "A\n.md"] {
            let mut bad = footer.clone();
            bad.position.as_mut().unwrap().anchors[1] = Some(invalid.into());
            assert!(!bad.valid());
        }
        let mut bad = footer.clone();
        bad.position.as_mut().unwrap().exceptions[1] = (0..=FooterPosition::MAX_FOLDS)
            .map(|i| format!("{i}.md"))
            .collect();
        assert!(!bad.valid());
        for (path, height, filter) in [
            ("А.md", 127, ""),
            ("А.md", 961, ""),
            ("А.md", 276, "\n"),
            ("unknown.md", 276, ""),
        ] {
            let mut bad = layout.clone();
            bad.document_footers.insert(
                path.into(),
                DocumentFooter {
                    height,
                    filter: filter.into(),
                    ..footer.clone()
                },
            );
            state.last = Some(bad);
            assert!(state.validate().is_err());
        }
        layout.document_footers.clear();
        for outline in [true, false] {
            let slot = if outline {
                &mut layout.outline_pin
            } else {
                &mut layout.property_pin
            };
            *slot = Some("unknown.md".into());
            state.last = Some(layout.clone());
            assert!(state.validate().is_err());
            let slot = if outline {
                &mut layout.outline_pin
            } else {
                &mut layout.property_pin
            };
            *slot = Some("А.md".into());
        }
        state.last = Some(layout);
        v.save_layouts(&Layouts::default(), &state).unwrap();
        assert_eq!(v.layouts().unwrap(), state);
        for case in 0..13 {
            let mut bad = state.clone();
            let split = bad.last.as_mut().unwrap().split.as_mut().unwrap();
            match case {
                0 => split.current.clear(),
                1 => split.selected = "Missing.md".into(),
                2 => split.other.push(view("А.md")),
                3 => split.other.push(view("Unknown.md")),
                4 => split.back.push("../outside.md".into()),
                5 => split.ratio = 149,
                6 => split.ratio = 851,
                7 => split.empty_tabs.push(true),
                8 => split.empty_slots = EmptySlots(vec![1, 0]),
                9 => split.empty_slots = EmptySlots(vec![2]),
                10 => split.empty_slots = EmptySlots(vec![0, 0, 1]),
                11 => split.other[0].scroll_anchor = Some((0, 10_000)),
                _ => split.other[0].selections.push((7, 3, false)),
            }
            assert!(v.save_layouts(&state, &bad).is_err());
        }
        assert_eq!(v.layouts().unwrap(), state);
    }
    #[test]
    fn pdf_tabs_validate_positions_and_exclusive_selection() {
        let old = serde_json::to_value(Layout::default()).unwrap();
        assert!(old.get("pdfs").is_none());
        let mut layout: Layout = serde_json::from_value(old).unwrap();
        let a = PdfState {
            continuous: false,
            spread: Default::default(),
            width_top: None,
            sidebar: None,
            text_selection: None,
            region: None,
            link: None,
            path: "Книги/A.PDF".into(),
            page: 24,
            zoom: 5,
            scroll: [72, 651],
            active: true,
        };
        let b = PdfState {
            continuous: false,
            spread: Default::default(),
            width_top: None,
            sidebar: None,
            text_selection: None,
            region: None,
            link: None,
            path: "B.pdf".into(),
            page: 1,
            zoom: 0,
            scroll: [0, 0],
            active: false,
        };
        let mut width = a.clone();
        width.zoom = PdfState::FIT_WIDTH;
        width.width_top = Some(32768);
        assert!(!width.valid_view());
        width.scroll = [0, 9000];
        assert!(width.valid_view());
        let restored: PdfState =
            serde_json::from_slice(&serde_json::to_vec(&width).unwrap()).unwrap();
        assert_eq!(restored, width);
        let mut height = width.clone();
        height.zoom = PdfState::FIT_HEIGHT;
        height.scroll = [9000, 0];
        assert!(!height.valid_view());
        height.width_top = None;
        height.continuous = false;
        assert!(height.valid_view());
        height.scroll[1] = 15;
        assert!(!height.valid_view());
        height.continuous = true;
        assert!(height.valid_view());
        assert_eq!(
            serde_json::from_slice::<PdfState>(&serde_json::to_vec(&height).unwrap()).unwrap(),
            height
        );
        width.zoom = 137;
        width.scroll = [0, 800];
        assert!(!width.valid_view());
        width.width_top = None;
        assert!(width.valid_view());
        layout.pdfs = vec![a.clone(), b];
        layout.file_slots = vec![("B.pdf".into(), 0), (a.path.clone(), 0)];
        let placement = Placement {
            size: [700, 590],
            offset: [24, 30],
            maximized: false,
            display: None,
        };
        layout
            .file_windows
            .insert(a.path.clone(), placement.clone());
        for (path, width) in [("missing.pdf", 700), ("B.pdf", 0)] {
            let mut bad = layout.clone();
            bad.file_windows.insert(
                path.into(),
                Placement {
                    size: [width, 590],
                    ..placement.clone()
                },
            );
            assert!(
                Layouts {
                    last: Some(bad),
                    ..Default::default()
                }
                .validate()
                .is_err()
            );
        }
        for slots in [
            vec![("C.pdf".into(), 0)],
            vec![("B.pdf".into(), 0), ("B.pdf".into(), 0)],
            vec![(a.path.clone(), 1)],
        ] {
            let mut bad = layout.clone();
            bad.file_slots = slots;
            assert!(
                Layouts {
                    last: Some(bad),
                    ..Default::default()
                }
                .validate()
                .is_err()
            );
        }
        let good = Layouts {
            last: Some(layout),
            ..Default::default()
        };
        good.validate().unwrap();
        assert_eq!(
            serde_json::from_slice::<Layouts>(&serde_json::to_vec(&good).unwrap()).unwrap(),
            good
        );
        assert!(
            serde_json::to_value(&good).unwrap()["last"]["pdfs"][1]
                .get("scroll")
                .is_none()
        );
        for case in 0..12 {
            let mut bad = good.clone();
            let l = bad.last.as_mut().unwrap();
            let b = &mut l.pdfs[1];
            match case {
                0 => b.page = 0,
                1 => b.zoom = -1,
                2 => b.zoom = 6,
                3 => b.active = true,
                4 => b.path = a.path.clone(),
                5 => b.path = "../B.pdf".into(),
                6 => b.path = "B.md".into(),
                7 => b.path = ".obsidian/B.pdf".into(),
                8 => b.path = r"C:\B.pdf".into(),
                9 => b.scroll = [0, 5],
                10 => {
                    b.zoom = 5;
                    b.scroll = [u16::MAX, 0]
                }
                _ => l.boards.push(BoardState {
                    selection: None,
                    path: "A.canvas".into(),
                    zoom: 1.,
                    pan: [0.; 2],
                    active: true,
                }),
            }
            assert!(bad.validate().is_err(), "{case}");
        }
    }
    #[test]
    fn board_tabs_have_unique_paths_and_one_active_view() {
        let a = BoardState {
            selection: None,
            path: "Доска.canvas".into(),
            zoom: 1.5,
            pan: [-150., 45.],
            active: true,
        };
        let b = BoardState {
            path: "Архив/Доска.canvas".into(),
            active: false,
            ..a.clone()
        };
        let mut layout = Layout::default();
        assert!(
            serde_json::to_value(&layout)
                .unwrap()
                .get("boards")
                .is_none()
        );
        layout.boards = vec![a.clone(), b.clone()];
        let validate = |l: &Layout| {
            Layouts {
                last: Some(l.clone()),
                ..Default::default()
            }
            .validate()
        };
        validate(&layout).unwrap();
        assert_eq!(
            serde_json::from_slice::<Layout>(&serde_json::to_vec(&layout).unwrap()).unwrap(),
            layout
        );
        for invalid in [
            BoardState {
                active: true,
                ..b.clone()
            },
            BoardState {
                path: a.path.clone(),
                ..b.clone()
            },
            BoardState {
                path: "../Доска.canvas".into(),
                ..b.clone()
            },
            BoardState {
                path: "README.md".into(),
                ..b.clone()
            },
            BoardState {
                pan: [f32::NAN, 0.],
                ..b.clone()
            },
            BoardState { zoom: 0., ..b },
        ] {
            layout.boards[1] = invalid;
            assert!(validate(&layout).is_err())
        }
    }
    #[test]
    fn window_placement_is_optional_and_validated() {
        let placement = Placement {
            display: Some("1234-abcd".into()),
            offset: [-120, 32],
            size: [1024, 680],
            maximized: true,
        };
        let mut layout = Layout::default();
        let old = serde_json::to_value(&layout).unwrap();
        assert!(old.get("window").is_none());
        assert_eq!(serde_json::from_value::<Layout>(old).unwrap(), layout);
        layout.window = Some(placement);
        let mut layouts = Layouts {
            last: Some(layout),
            ..Default::default()
        };
        assert!(layouts.validate().is_ok());
        let json = serde_json::to_string(&layouts).unwrap();
        assert_eq!(serde_json::from_str::<Layouts>(&json).unwrap(), layouts);
        layouts.last.as_mut().unwrap().window.as_mut().unwrap().size = [0, 800];
        assert!(layouts.validate().is_err());
    }
    #[test]
    fn layout_isolation_stale_writer_and_failure() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let v = Vault::open(a.path()).unwrap();
        let old = v.layouts().unwrap();
        let mut data = old.clone();
        let layout = Layout {
            tabs: vec![View {
                outline: None,
                window: None,
                detached: true,
                window_tab: None,
                window_order: None,
                path: "Папка/А.md".into(),
                pinned: true,
                revision: "123".into(),
                selections: vec![(0, 2, true)],
                live_override: None,
                table_anchor_right: None,
                scroll: (0, -21),
                detached_reading: None,
                reading_folds: None,
                editor_folds: None,
                scroll_anchor: None,
                block_scroll: false,
                reading_y: -92,
                reading_anchor: Some((1, 5)),
                reading: Some(true),
            }],
            ..Layout::default()
        };
        let legacy = serde_json::to_string(&layout).unwrap();
        assert!(!legacy.contains("\"outline\""));
        assert_eq!(serde_json::from_str::<Layout>(&legacy).unwrap(), layout);
        let mut with_outline = layout.clone();
        let outline = OutlineState {
            follow_paused: true,
            start: 0,
            filter: Some(OutlineFilter {
                query: "Задача".into(),
                scroll_y: 45,
            }),
            folded: vec![0, 12, 120],
            limit: 300,
            scroll_y: 456,
        };
        with_outline.tabs[0].outline = Some(outline.clone());
        data.last = Some(with_outline.clone());
        data.validate().unwrap();
        assert_eq!(
            serde_json::from_slice::<Layouts>(&serde_json::to_vec(&data).unwrap()).unwrap(),
            data
        );
        let mut legacy_outline = serde_json::to_value(&outline).unwrap();
        legacy_outline.as_object_mut().unwrap().remove("filter");
        legacy_outline
            .as_object_mut()
            .unwrap()
            .remove("follow_paused");
        let legacy_state = serde_json::from_value::<OutlineState>(legacy_outline).unwrap();
        assert!(legacy_state.filter.is_none());
        assert!(!legacy_state.follow_paused);
        assert!(
            serde_json::to_value(legacy_state)
                .unwrap()
                .get("follow_paused")
                .is_none()
        );
        for case in 0..11 {
            let mut bad = with_outline.clone();
            let state = bad.tabs[0].outline.as_mut().unwrap();
            match case {
                0 => state.folded = vec![2, 2],
                1 => state.folded = vec![7, 1],
                2 => state.folded = vec![usize::MAX],
                3 => state.scroll_y = u32::MAX,
                4 => state.limit = 149,
                5 => state.limit = OutlineState::MAX_ROWS + 1,
                6 => state.filter.as_mut().unwrap().query = " ".into(),
                7 => state.filter.as_mut().unwrap().query = "x\ny".into(),
                8 => state.filter.as_mut().unwrap().query = "Я".repeat(2049),
                9 => state.filter.as_mut().unwrap().scroll_y = u32::MAX,
                _ => state.folded = (0..=OutlineState::MAX_FOLDS).collect(),
            }
            data.last = Some(bad);
            assert!(data.validate().is_err());
        }
        let mut group = layout.clone();
        let mut second = group.tabs[0].clone();
        second.path = "Б.md".into();
        group.tabs.push(second);
        for tab in &mut group.tabs {
            tab.window_tab = Some(1);
        }
        group.window_blanks.insert(1, vec![false, true]);
        for (leader, slots) in [
            (0, vec![0]),
            (1, vec![2]),
            (1, vec![1, 0]),
            (1, vec![0, 0, 0]),
        ] {
            let mut bad = group.clone();
            bad.window_slots.insert(leader, EmptySlots(slots));
            data.last = Some(bad);
            assert!(data.validate().is_err());
        }
        group.window_slots.insert(1, EmptySlots(vec![0, 1]));
        for tabs in [vec![], vec![false], vec![true, true]] {
            let mut invalid = group.clone();
            invalid.blank_windows.push(BlankWindow {
                stacked: false,
                quick_tabs: Default::default(),
                search: None,
                panel: None,
                window: None,
                tabs,
                mirrors: Default::default(),
            });
            data.last = Some(invalid);
            assert!(data.validate().is_err());
        }
        group.blank_windows.push(BlankWindow {
            stacked: false,
            quick_tabs: Default::default(),
            search: None,
            panel: None,
            mirrors: Default::default(),
            window: None,
            tabs: vec![true, false],
        });
        assert_eq!(
            serde_json::from_str::<Layout>(&serde_json::to_string(&group).unwrap()).unwrap(),
            group
        );
        for (i, tabs) in [
            (0, vec![true]),
            (2, vec![true]),
            (1, vec![true, true]),
            (1, vec![]),
        ] {
            let mut invalid = group.clone();
            invalid.window_blanks.insert(i, tabs);
            data.last = Some(invalid);
            assert!(data.validate().is_err());
        }
        data.last = Some(group);
        assert!(data.validate().is_ok());
        let tabs = &mut data.last.as_mut().unwrap().tabs;
        tabs[0].window_order = Some(1);
        tabs[1].window_order = Some(1);
        assert!(data.validate().is_err());
        data.last.as_mut().unwrap().tabs[1].window_order = Some(0);
        assert!(data.validate().is_ok());
        for index in [Some(0), Some(2), None] {
            data.last.as_mut().unwrap().tabs[1].window_tab = index;
            assert!(data.validate().is_err());
        }
        data.named.insert("Разбор".into(), layout.clone());
        data.last = Some(layout);
        v.save_layouts(&old, &data).unwrap();
        assert_eq!(Vault::open(a.path()).unwrap().layouts().unwrap(), data);
        assert_eq!(Vault::open(b.path()).unwrap().layouts().unwrap(), old);
        assert!(v.save_layouts(&old, &old).is_err());
        FAIL_SYNC.set(Some(0));
        assert!(v.save_layouts(&data, &old).is_err());
        assert_eq!(v.layouts().unwrap(), data);
        let mut bad = data.clone();
        bad.last.as_mut().unwrap().tabs[0].path = "../outside.md".into();
        assert!(v.save_layouts(&data, &bad).is_err());
        assert_eq!(v.layouts().unwrap(), data);
        assert_eq!(a.path().read_dir().unwrap().count(), 0);
    }
    #[test]
    fn pathless_tabs_allow_only_one_selection() {
        let mut data = Layouts {
            last: Some(Layout {
                empty_tabs: vec![false, true],
                ..Default::default()
            }),
            ..Default::default()
        };
        data.validate().unwrap();
        let raw = serde_json::to_string(&data).unwrap();
        assert_eq!(data, serde_json::from_str(&raw).unwrap());
        data.last.as_mut().unwrap().empty_tabs[0] = true;
        assert!(data.validate().is_err());
    }
    #[test]
    fn sidebar_anchors_require_valid_headers_and_window_slots() {
        let mut layout = Layout::default();
        assert!(
            serde_json::to_value(&layout)
                .unwrap()
                .get("sidebar_positions")
                .is_none()
        );
        let anchor = SidebarAnchor {
            first: "outline".into(),
            clipped: 11,
            vertical: true,
            active: Some("history".into()),
        };
        assert!(anchor.valid("inspector"));
        assert!(!anchor.valid("docked"));
        assert!(!anchor.valid("navigation"));
        assert!(
            !SidebarAnchor {
                clipped: 4097,
                ..anchor.clone()
            }
            .valid("inspector")
        );
        assert!(
            !SidebarAnchor {
                active: Some("files".into()),
                ..anchor.clone()
            }
            .valid("inspector")
        );
        let headers = SidebarPositions::from([("inspector".into(), anchor)]);
        layout.sidebar_positions.insert(0, headers.clone());
        let mut layouts = Layouts {
            last: Some(layout),
            ..Layouts::default()
        };
        layouts.validate().unwrap();
        let bytes = serde_json::to_vec(&layouts).unwrap();
        assert_eq!(serde_json::from_slice::<Layouts>(&bytes).unwrap(), layouts);
        layouts
            .last
            .as_mut()
            .unwrap()
            .sidebar_positions
            .insert(1, headers);
        assert!(layouts.validate().is_err());
    }

    #[test]
    fn search_layout_legacy_and_explicit_panes() {
        let mut old = Layout::default();
        assert!(!old.shows_search());
        old.search_focus = true;
        assert!(old.shows_search());
        old.search_focus = false;
        old.query = "маяк".into();
        let data = serde_json::to_string(&old).unwrap();
        assert!(!data.contains("search_open"));
        assert!(
            serde_json::from_str::<Layout>(&data)
                .unwrap()
                .shows_search()
        );
        let mut layouts = Layouts::default();
        old.search_open = Some(false);
        layouts.named.insert("Файлы".into(), old.clone());
        old.bookmarks = true;
        layouts.last = Some(old);
        layouts.validate().unwrap();
        let bytes = serde_json::to_vec(&layouts).unwrap();
        let mut saved: Layouts = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(saved, layouts);
        assert!(!saved.named["Файлы"].shows_search());
        assert_eq!(saved.named["Файлы"].query, "маяк");
        saved.last.as_mut().unwrap().search_focus = true;
        assert!(saved.validate().is_err());
    }
    #[test]
    fn layout_does_not_replace_unknown_fields() {
        let a = tempfile::tempdir().unwrap();
        let v = Vault::open(a.path()).unwrap();
        let dir = v.state_dir("layouts", &v.root).unwrap();
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        let raw = r#"{"named":{},"last":null,"future":true}"#;
        fs::write(&file, raw).unwrap();
        assert!(v.layouts().is_err());
        assert!(
            v.save_layouts(&Layouts::default(), &Layouts::default())
                .is_err()
        );
        assert_eq!(fs::read_to_string(file).unwrap(), raw);
    }
}
/// Sorted note indices before which the first pathless tabs appear.
/// Remaining pathless tabs follow attachments, as in older layouts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EmptySlots(Vec<usize>);

impl EmptySlots {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    fn valid(&self, count: usize, notes: usize) -> bool {
        self.0.len() <= count && self.0.is_sorted() && self.0.last().is_none_or(|&n| n < notes)
    }
    pub fn retain_notes(&mut self, notes: usize) {
        self.0.truncate(self.tail(notes));
    }
    /// File ranks count notes and pathless tabs, whereas empty slots count only
    /// notes. Map both against the original order before discarding any notes.
    /// Return the original index of the selected survivor, preferring its successor.
    pub fn compact_group(
        &mut self,
        present: &[bool],
        files: &mut [(String, usize)],
        selected: usize,
    ) -> Option<usize> {
        let removed: Vec<_> = present
            .iter()
            .enumerate()
            .filter_map(|(i, &keep)| (!keep).then_some(i))
            .collect();
        let ranks: Vec<_> = removed
            .iter()
            .map(|&i| self.visual(i, present.len(), 0))
            .collect();
        for (_, rank) in files {
            *rank -= ranks.partition_point(|pos| *pos < *rank);
        }
        for slot in &mut self.0 {
            *slot -= removed.partition_point(|index| *index < *slot);
        }
        self.retain_notes(present.len() - removed.len());
        Self::surviving_note(present, selected)
    }

    pub fn surviving_note(present: &[bool], selected: usize) -> Option<usize> {
        let at = selected.min(present.len());
        (at..present.len())
            .chain((0..at).rev())
            .find(|&i| present[i])
    }
    /// Compact a window's editors in strip order, keeping pathless tabs between
    /// the same surviving neighbours. If the selection vanished, prefer the
    /// next editor, then the last predecessor. Trailing blanks are implicit.
    pub fn compact_window<T>(
        &mut self,
        members: impl IntoIterator<Item = Option<T>>,
        selected: usize,
    ) -> (Vec<T>, Option<usize>) {
        let mut kept = Vec::new();
        let mut slot = 0;
        let mut focus = 0;
        for (i, member) in members.into_iter().enumerate() {
            if i == selected {
                focus = kept.len();
            }
            while self.0.get(slot) == Some(&i) {
                self.0[slot] = kept.len();
                slot += 1;
            }
            if let Some(editor) = member {
                kept.push(editor);
            }
        }
        self.retain_notes(kept.len());
        let selected = kept.len().checked_sub(1).map(|last| focus.min(last));
        (kept, selected)
    }
    pub fn tail(&self, notes: usize) -> usize {
        self.0.partition_point(|&n| n < notes)
    }
    pub fn before(&self, note: usize) -> std::ops::Range<usize> {
        self.tail(note)..self.0.partition_point(|&n| n <= note)
    }
    pub fn insert(&mut self, before: usize) -> usize {
        let i = self.before(before).end;
        self.0.insert(i, before);
        i
    }
    /// Return the destination Markdown index and keep the order of every
    /// other item. A single auxiliary item is the main strip's drop spacer.
    pub fn place_note(
        &mut self,
        from: Option<usize>,
        position: usize,
        notes: usize,
        extra: usize,
        blanks: usize,
    ) -> usize {
        self.retain_notes(notes);
        let from = from.filter(|&i| i < notes);
        let end = notes + self.0.len();
        let mut boundary = if extra > 1 {
            position.min(end)
        } else {
            position - position.saturating_sub(end).min(extra)
        };
        boundary = boundary.min(notes + blanks);
        if let Some(i) = from {
            if self.visual(i, notes, extra) < boundary {
                boundary -= 1;
            }
            self.close_note(i);
        }
        let remaining = notes - usize::from(from.is_some());
        // Keep trailing blanks implicit unless the new note follows them.
        let mut preceding = 0;
        while preceding < blanks
            && self.0.get(preceding).copied().unwrap_or(remaining) + preceding < boundary
        {
            preceding += 1;
        }
        if preceding > self.0.len() {
            self.0.resize(preceding, remaining);
        }
        for slot in self.0.iter_mut().skip(preceding) {
            *slot += 1;
        }
        self.retain_notes(remaining + 1);
        boundary - preceding
    }

    /// Insert at a visible boundary. Auxiliary tabs remain a single block.
    pub fn insert_visual(
        &mut self,
        position: usize,
        notes: usize,
        extra: usize,
        count: usize,
    ) -> usize {
        self.retain_notes(notes);
        let logical = self.logical(position, notes, extra);
        if logical < notes {
            return self.insert(logical);
        }
        if logical < notes + extra {
            return self.0.len();
        }
        let i = (logical - notes - extra).min(count);
        if let Some(&slot) = self.0.get(i) {
            self.0.insert(i, slot);
        }
        i
    }
    pub fn remove(&mut self, index: usize) -> Option<usize> {
        (index < self.0.len()).then(|| self.0.remove(index))
    }
    pub fn replace_with_note(&mut self, index: usize) -> Option<usize> {
        let at = self.remove(index)?;
        for slot in &mut self.0[index..] {
            *slot += 1;
        }
        Some(at)
    }
    pub fn close_note(&mut self, index: usize) {
        for slot in &mut self.0 {
            if *slot > index {
                *slot -= 1;
            }
        }
    }
    // Logical indices enumerate Markdown, then auxiliary items, then pathless tabs.
    pub fn visual(&self, index: usize, notes: usize, extra: usize) -> usize {
        if index < notes {
            return index + self.before(index).end;
        }
        if index < notes + extra {
            return index + self.tail(notes);
        }
        let i = index - notes - extra;
        self.0
            .get(i)
            .filter(|&&slot| slot < notes)
            .map_or(index, |slot| slot + i)
    }
    pub fn logical(&self, position: usize, notes: usize, extra: usize) -> usize {
        let mut lo = 0;
        let mut hi = self.tail(notes);
        while lo < hi {
            let i = (lo + hi) / 2;
            match (self.0[i] + i).cmp(&position) {
                std::cmp::Ordering::Equal => return notes + extra + i,
                std::cmp::Ordering::Less => lo = i + 1,
                std::cmp::Ordering::Greater => hi = i,
            }
        }
        if position < notes + extra + lo {
            position - lo
        } else {
            position
        }
    }
}

#[test]
fn group_compaction_preserves_mixed_slots_and_focus() {
    // A, blank, B, blank, C, D, blank. Files occupy the gaps between items.
    let mut slots = EmptySlots::default();
    slots.insert(1);
    slots.insert(2);
    let mut files: Vec<_> = (0..=7).map(|i| (format!("{i}.pdf"), i)).collect();
    let focus = slots.compact_group(&[false, true, false, true], &mut files, 2);
    assert_eq!(focus, Some(3));
    assert_eq!(
        files.iter().map(|f| f.1).collect::<Vec<_>>(),
        [0, 0, 1, 2, 3, 3, 4, 5]
    );
    assert_eq!(
        (0..5).map(|i| slots.logical(i, 2, 0)).collect::<Vec<_>>(),
        [2, 0, 3, 1, 4]
    );
    assert_eq!(slots.compact_group(&[true, false], &mut files, 1), Some(0));
    assert_eq!(slots.compact_group(&[false], &mut files, 0), None);
    assert!(slots.is_empty());
    assert_eq!(files.last().unwrap().1, 3);
}

#[test]
fn placing_a_note_preserves_visual_order_across_empty_tabs() {
    for mask in 0..128usize {
        let mut old = Vec::new();
        let mut slots = EmptySlots::default();
        let (mut notes, mut blanks) = (0, 0);
        for bit in 0..7 {
            if mask & (1 << bit) == 0 {
                old.push(Some(notes));
                notes += 1;
            } else {
                old.push(None);
                slots.insert(notes);
                blanks += 1;
            }
        }
        slots.retain_notes(notes);
        for pos in 0..=old.len() {
            for id in 0..=notes {
                let mut expected = old.clone();
                expected.insert(pos, Some(notes + 1));
                expected.retain(|v| *v != Some(id));
                let mut updated = slots.clone();
                let index = updated.place_note((id < notes).then_some(id), pos, notes, 0, blanks);
                let mut order = (0..notes).filter(|&n| n != id).collect::<Vec<_>>();
                order.insert(index, notes + 1);
                assert!(updated.valid(blanks, order.len()));
                let actual = (0..expected.len())
                    .map(|i| order.get(updated.logical(i, order.len(), 0)).copied())
                    .collect::<Vec<_>>();
                assert_eq!(actual, expected, "mask {mask}, pos {pos}, id {id}");
            }
        }
    }
    let mut slots = EmptySlots(vec![0]);
    assert_eq!(slots.place_note(None, 4, 1, 1, 2), 1);
    assert_eq!(slots, EmptySlots(vec![0, 1]));
    let mut slots = EmptySlots(vec![0]);
    assert_eq!(slots.place_note(None, 5, 1, 2, 2), 1);
    assert_eq!(slots, EmptySlots(vec![0]));
}

#[test]
fn inserting_between_blanks_preserves_every_other_position() {
    for notes in 0..=4 {
        for count in 0..=5 {
            let mut initial = EmptySlots::default();
            for i in 0..count.min(notes) {
                initial.insert(i);
            }
            for pos in 0..=notes + count {
                let mut slots = initial.clone();
                let i = slots.insert_visual(pos, notes, 0, count);
                assert_eq!(slots.visual(notes + i, notes, 0), pos);
                for old in 0..notes + count {
                    let before = initial.visual(old, notes, 0);
                    assert_eq!(
                        slots.visual(old + usize::from(old >= notes + i), notes, 0),
                        before + usize::from(before >= pos)
                    );
                }
                slots.remove(i);
                assert_eq!(slots, initial);
            }
        }
    }
}
#[test]
fn empty_tab_order_roundtrips_with_attachments_and_replacement() {
    let mut slots = EmptySlots(vec![0, 1, 1, 3]);
    for notes in 0..=5 {
        for extra in 0..=3 {
            let mut expected = Vec::new();
            for i in 0..notes {
                expected.extend(slots.before(i).map(|k| notes + extra + k));
                expected.push(i);
            }
            expected.extend(notes..notes + extra);
            expected.extend(notes + extra + slots.tail(notes)..notes + extra + 6);
            for (p, &index) in expected.iter().enumerate() {
                assert_eq!(slots.visual(index, notes, extra), p);
                assert_eq!(slots.logical(p, notes, extra), index);
            }
        }
    }
    assert_eq!(slots.replace_with_note(1), Some(1));
    assert_eq!(slots.0, [0, 2, 4]);
    slots.close_note(1);
    assert_eq!(slots.0, [0, 1, 3]);
    assert_eq!(slots.insert(1), 2);
    slots.retain_notes(2);
    assert_eq!(slots.0, [0, 1, 1]);
}
