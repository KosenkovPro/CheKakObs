use super::*;
use resvg::{tiny_skia, usvg};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

pub(super) const EMPTY_TITLE: &str = "Новая вкладка";

#[derive(Default)]
pub(super) struct Labels {
    visible: [Range<usize>; 2],
    titles: BTreeMap<String, Option<Arc<RenderImage>>>,
    light: bool,
}

// Keep the selected spine and room for the editor even in a narrow split.
fn visible(width: f32, count: usize, index: usize) -> Range<usize> {
    let n = (((width - 220.) / 32.) as usize).max(1).min(count);
    let start = index.saturating_sub(n / 2).min(count - n);
    start..start + n
}

fn label(path: &str, light: bool) -> Option<Arc<RenderImage>> {
    static FONTS: std::sync::OnceLock<Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        if let Some(dir) = std::env::var_os("WINDIR") {
            let _ = db.load_font_file(std::path::PathBuf::from(dir).join("Fonts/segoeui.ttf"));
        }
        if db.is_empty() {
            db.load_system_fonts();
        }
        db.set_sans_serif_family(crate::fonts::svg_face(&db));
        Arc::new(db)
    });
    let text = path
        .rsplit('/')
        .next()?
        .trim_end_matches(".md")
        .chars()
        .take(40)
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let color = if light { "#272433" } else { "#eeeaf9" };
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="22" height="320"><text transform="translate(6 0) rotate(90)" font-family="sans-serif" font-size="14" fill="{color}">{text}</text></svg>"#
    );
    let opt = usvg::Options {
        fontdb: fonts.clone(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&svg, &opt).ok()?;
    let mut pixels = tiny_skia::Pixmap::new(44, 640)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(2., 2.),
        &mut pixels.as_mut(),
    );
    let mut raw = pixels.take();
    if raw.iter().all(|v| *v == 0) {
        return None;
    }
    for p in raw.as_chunks_mut::<4>().0 {
        gpui::swap_rgba_pa_to_bgra(p)
    }
    let buf = image::RgbaImage::from_raw(44, 640, raw)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buf)])))
}
impl Labels {
    pub fn visible(&self, other: bool, i: usize) -> bool {
        self.visible[other as usize].contains(&i)
    }
    pub fn title(&self, path: &str, i: usize) -> AnyElement {
        match self.titles.get(path) {
            Some(Some(image)) => img(image.clone())
                .flex_none()
                .w(px(22.))
                .h(px(320.))
                .into_any_element(),
            _ => div().child((i + 1).to_string()).into_any_element(),
        }
    }
}

pub(super) struct Spine<'a> {
    pub title: &'a str,
    pub active: bool,
    // Notes followed by blanks. File views are addressed by their full path.
    pub document: Option<usize>,
}
impl Desk {
    pub(super) fn spines(&self, other: bool) -> Vec<Spine<'_>> {
        let tabs = self.strip_tabs(other);
        let (blanks, _) = self.blank_order(other);
        let selected = if other {
            Some(&self.split.as_ref().unwrap().state.selected)
        } else {
            self.tabs.get(self.active).map(|t| &t.n.path)
        };
        let note_active = !blanks.contains(&true)
            && if other {
                self.other_file_path().is_none()
            } else {
                !self.special_view()
            };
        let document = |i: usize| {
            let (title, active) = if let Some(t) = tabs.get(i) {
                (
                    t.n.path.as_str(),
                    note_active && Some(&t.n.path) == selected,
                )
            } else {
                (EMPTY_TITLE, blanks[i - tabs.len()])
            };
            Spine {
                title,
                active,
                document: Some(i),
            }
        };
        let row = self.pane_row(tabs.len(), other);
        row.order
            .iter()
            .filter_map(|&id| {
                if let Some(k) = row.file(id) {
                    let (title, active) = row.files[k];
                    Some(Spine {
                        title,
                        active,
                        document: None,
                    })
                } else if id < tabs.len() {
                    Some(document(id))
                } else if id >= row.blank_start() {
                    Some(document(tabs.len() + (id - row.blank_start())))
                } else {
                    None
                }
            })
            .collect()
    }
    pub(super) fn file_spine(
        &self,
        item: &Spine<'_>,
        position: usize,
        other: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let path = item.title.to_owned();
        let tip = path.clone();
        let hover = self.chrome_hover();
        let d = div().id(("file-spine", position));
        #[cfg(all(test, windows))]
        let d = smoke::toolbar_point(d, 185000 + position);
        d.flex_none()
            .flex()
            .flex_col()
            .items_center()
            .w(px(32.))
            .h_full()
            .pt_3()
            .bg(self.panel())
            .border_r_1()
            .border_color(hover)
            .overflow_hidden()
            .when(item.active, |d| d.bg(self.tab_surface()))
            .when(!item.active, |d| d.hover(move |d| d.bg(hover)))
            .cursor_pointer()
            .child(self.labels.title(item.title, position))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| s.activate_file(path.clone(), other, w, cx)))
    }

    pub(super) fn select_tab(&mut self, c: Cmd, w: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.group_tabs();
        let pdf_start = tabs.len() + self.boards.len() + self.bases.len();
        let web_start = pdf_start + self.pdf.tabs.len();
        let empty_start = web_start + self.web.items.len();
        let keys = self.file_row(tabs.len()).keys();
        let n = keys.len();
        if n == 0
            || self
                .tabs
                .get(self.active)
                .is_some_and(|t| t.e.read(cx).is_composing())
        {
            return;
        }
        let i = self
            .boards
            .iter()
            .position(|b| b.active)
            .map(|pos| tabs.len() + pos)
            .or_else(|| {
                self.bases
                    .iter()
                    .position(|b| b.active)
                    .map(|pos| tabs.len() + self.boards.len() + pos)
            })
            .or_else(|| {
                self.pdf
                    .tabs
                    .iter()
                    .position(|p| p.active)
                    .map(|pos| pdf_start + pos)
            })
            .or_else(|| self.web.active.map(|i| web_start + i))
            .or_else(|| self.empty_index().map(|i| empty_start + i))
            .or_else(|| {
                tabs.iter()
                    .position(|t| t.n.path == self.tabs[self.active].n.path)
            })
            .unwrap_or(n);
        let i = keys.iter().position(|&v| v == i).unwrap_or(n);
        let target = match c {
            Cmd::Cycle(true) => (i + 1) % n,
            Cmd::Cycle(false) => (i + n - 1) % n,
            Cmd::TabNumber(9) => n - 1,
            Cmd::TabNumber(k) => k.saturating_sub(1),
            _ => return,
        };
        if target == i && self.graph.is_none() {
            return;
        }
        if target >= n {
            return;
        }
        let target = keys[target];
        if target >= empty_start {
            self.show_empty(Some(target - empty_start), w, cx)
        } else if target >= web_start {
            self.focus_web_tab(target - web_start, w, cx)
        } else if target >= pdf_start {
            self.select_pdf(self.pdf.tabs[target - pdf_start].path.clone(), w, cx)
        } else if let Some(t) = tabs.get(target) {
            self.navigate(t.n.path.clone(), w, cx)
        } else if let Some(state) = self.boards.get(target - tabs.len()) {
            self.show_board(state.path.clone(), w, cx)
        } else if let Some(state) = self.bases.get(target - tabs.len() - self.boards.len()) {
            self.show_base(state.path.clone(), None, w, cx)
        }
    }
    pub(super) fn is_stack(&self, other: bool) -> bool {
        self.graph.is_none()
            && if other {
                self.split.as_ref().is_some_and(|p| p.state.stacked)
            } else {
                self.stacked
                    && ((!self.special_view() && !self.tabs.is_empty())
                        || self.empty_index().is_some()
                        || self.base.is_some()
                        || self.board.is_some()
                        || self.pdf.active.is_some())
            }
    }
    pub(super) fn stack_area(&self, other: bool, area: Div, cx: &Context<Self>) -> Div {
        if !self.is_stack(other) {
            return area;
        }
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(self.tab_strip(other, Some(area), cx))
    }
    pub(super) fn prepare_stack(&mut self, width: f32, cx: &mut Context<Self>) {
        let mut wanted = BTreeSet::new();
        for other in [false, true] {
            if !self.is_stack(other) {
                continue;
            }
            let span = match &self.split {
                Some(p) if !p.state.down => {
                    let r = p.state.ratio as f32 / 1000.;
                    width
                        * if other == p.state.second_active {
                            r
                        } else {
                            1. - r
                        }
                }
                _ => width,
            };
            let spines = self.spines(other);
            let active = spines.iter().position(|v| v.active).unwrap_or_default();
            let range = visible(span, spines.len(), active);
            for item in &spines[range.clone()] {
                wanted.insert(item.title.to_owned());
            }
            self.labels.visible[other as usize] = range;
        }
        let light = self.appearance.light;
        self.labels.titles.retain(|path, data| {
            if self.labels.light == light && wanted.contains(path) {
                return true;
            }
            if let Some(image) = data.take() {
                cx.drop_image(image, None)
            }
            false
        });
        self.labels.light = light;
        for path in wanted {
            self.labels
                .titles
                .entry(path)
                .or_insert_with_key(|k| label(k, light));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::{label, visible};
    #[test]
    fn spine_range_tracks_active_tab() {
        assert_eq!(visible(120., 10, 7), 7..8);
        assert_eq!(visible(380., 10, 7), 5..10);
        assert_eq!(visible(380., 10, 0), 0..5);
        assert_eq!(visible(380., 10, 9), 5..10);
        assert_eq!(visible(380., 0, 0), 0..0);
    }
    #[test]
    #[cfg(windows)]
    fn rotated_titles_escape_markup() {
        for light in [true, false] {
            assert!(label("Путь/Ёж & 42.md", light).is_some());
        }
    }
}
