use super::*;
use crate::reading::{callout_color, callout_icons, colors, task_box};

// Render each paragraph against the original UTF-8 byte coordinates of the
// card. Keep single line breaks, leading/trailing whitespace and link offsets.
fn paragraph_runs(text: &str, part: std::ops::Range<usize>) -> Vec<std::ops::Range<usize>> {
    let mut runs = Vec::new();
    let mut start = part.start;
    let mut offset = start;
    let mut prior_end = None;
    let mut gap = false;
    for line in text[part.clone()].split_inclusive('\n') {
        if line.trim().is_empty() {
            gap = true;
        } else {
            if gap && let Some(end) = prior_end {
                runs.push(start..end);
                start = offset;
            }
            gap = false;
            prior_end = Some(offset + line.trim_end_matches(['\r', '\n']).len());
        }
        offset += line.len();
    }
    runs.push(start..part.end);
    runs
}

pub(super) type CardFolds =
    std::collections::HashMap<String, ([u8; 32], std::collections::BTreeMap<usize, bool>)>;

pub(super) fn append_card_images(
    data: &Board,
    previews: &std::collections::HashMap<String, CardPreview>,
    paths: &mut Vec<String>,
) {
    // Whole-card images and group backgrounds retain priority.
    for n in &data.nodes {
        if paths.len() >= 32 {
            break;
        }
        let Some(card) = previews.get(&n.id) else {
            continue;
        };
        for pic in card.visible_pictures() {
            if !paths.contains(&pic.path) {
                paths.push(pic.path.clone());
                if paths.len() >= 32 {
                    break;
                }
            }
        }
    }
}

impl View {
    pub(crate) fn visit_card_figures(&self, add: &mut impl FnMut(&vault::Figure)) {
        if self.scale() <= 0.22 {
            return;
        }
        let size = self.bounds.get().size;
        let nodes = self.selected_node.into_iter().chain(
            (0..self.data.nodes.len())
                .rev()
                .filter(|i| Some(*i) != self.selected_node),
        );
        for index in nodes {
            let Some(node) = self.data.nodes.get(index) else {
                continue;
            };
            let rect = self.screen(node);
            if rect.right() < px(0.)
                || rect.bottom() < px(0.)
                || rect.left() > size.width
                || rect.top() > size.height
            {
                continue;
            }
            if let Some(card) = self.previews.get(&node.id) {
                for (_, figure) in card.visible_figures() {
                    add(figure)
                }
            }
        }
    }

    fn refresh_card_images(&mut self) {
        if self.primary_images >= 32 {
            return;
        }
        let mut paths = self.images[..self.primary_images].to_vec();
        append_card_images(&self.data, &self.previews, &mut paths);
        if paths != *self.images {
            self.images = Arc::new(paths);
        }
    }

    // Give the selected card its own turn in the window's bounded image queue.
    pub(crate) fn selected_card_images(&self) -> Option<Vec<String>> {
        let n = self.data.nodes.get(self.selected_node?)?;
        let card = self.previews.get(&n.id)?;
        if !self.multi.is_empty() || self.scale() <= 0.22 {
            return None;
        }
        let mut paths = Vec::new();
        for pic in card.visible_pictures() {
            if !paths.contains(&pic.path) {
                paths.push(pic.path.clone());
                if paths.len() == 32 {
                    break;
                }
            }
        }
        (!paths.is_empty()).then_some(paths)
    }

    pub(super) fn showing_source(&self, id: &str, at: usize, f: &vault::Figure) -> bool {
        self.figure_sources.get(id).and_then(|set| set.get(&at)) == Some(f)
    }

    pub(super) fn reveal_figure(
        &mut self,
        id: &str,
        at: usize,
        f: &vault::Figure,
        source: bool,
    ) -> bool {
        if !self.previews.get(id).is_some_and(|p| {
            p.visible_figures()
                .any(|(r, key)| r.start == at && key == f)
        }) {
            return false;
        }
        if source {
            self.figure_sources
                .entry(id.to_owned())
                .or_default()
                .insert(at, f.clone());
        } else if let Some(set) = self.figure_sources.get_mut(id) {
            set.remove(&at);
            if set.is_empty() {
                self.figure_sources.remove(id);
            }
        }
        true
    }

    pub(super) fn restore_card_folds(&mut self) {
        self.restore_code_wrap();
        self.figure_sources.retain(|id,set|{
            let Some(card)=self.previews.get(id) else {return false};
            set.retain(|at,key|{
                let i=card.spans.partition_point(|(range,_)|range.start<*at);
                matches!(card.spans.get(i),Some((r,vault::Inline::Formula(f))) if r.start==*at && f==key)
            });
            !set.is_empty()
        });
        self.card_scroll
            .get_mut()
            .retain(|id, _| self.previews.contains_key(id));
        self.card_folds.retain(|id, (source, states)| {
            let Some(card) = self
                .previews
                .get_mut(id)
                .filter(|p| p.fold_source == Some(*source))
            else {
                return false;
            };
            for (&index, &collapsed) in states.iter() {
                if let Some(block) = card.blocks.get_mut(index) {
                    block.set_fold(collapsed);
                }
            }
            true
        });
        if !self.card_folds.is_empty() {
            self.refresh_card_images();
        }
    }

    pub(super) fn set_card_fold(&mut self, id: &str, block: usize, collapsed: bool) {
        if let Some(card) = self.previews.get_mut(id)
            && let Some(source) = card.fold_source
            && let Some(target) = card.blocks.get_mut(block)
            && target.set_fold(collapsed)
        {
            self.card_folds
                .entry(id.to_owned())
                .or_insert_with(|| (source, Default::default()))
                .1
                .insert(block, collapsed);
            self.invalidate_find_display();
            self.refresh_card_images();
        }
    }
}
use vault::{
    ColumnAlignment,
    board::{CardFold, CardPreview, CardStyle},
};

impl Desk {
    fn card_text(
        &self,
        view: &View,
        node: &Node,
        line: &vault::ReadingLine,
        part: std::ops::Range<usize>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let run = |range| self.card_text_run(view, node, line, range, cx);
        let mut start = part.start;
        let mut flow = div().flex().flex_wrap().items_center().min_w_0().w_full();
        let first = line.spans.partition_point(|(range, _)| range.end <= start);
        for (range, action) in line.spans[first..]
            .iter()
            .take_while(|(r, _)| r.start < part.end)
        {
            if range.start < start || range.end > part.end || range.is_empty() {
                continue;
            }
            if let vault::Inline::Formula(f) = action {
                if let Some(image) = self.figures.scaled_view(f, view.scale().min(4.)) {
                    if start < range.start {
                        flow =
                            flow.child(div().min_w_0().max_w_full().child(run(start..range.start)));
                    }
                    let at = range.start;
                    let id = node.id.clone();
                    let key = f.clone();
                    let scope = view.bounds.clone();
                    let source = view.showing_source(&id, at, f);
                    let lang = self.appearance.language;
                    let hint = if source {
                        lang.text("Показать результат", "Show rendering")
                    } else {
                        lang.text("Показать исходный текст", "Show source")
                    };
                    let matched = view.preview_mark(&node.id, range.clone()).is_some();
                    let content = if source {
                        div()
                            .min_w_0()
                            .max_w_full()
                            .map(crate::fonts::code_style)
                            .child(run(range.clone()))
                            .into_any_element()
                    } else if matched {
                        div()
                            .min_w_0()
                            .max_w_full()
                            .child(run(range.clone()))
                            .child(image)
                            .into_any_element()
                    } else {
                        image
                    };
                    let button = div()
                        .id(SharedString::from(format!("canvas-figure-{at}-{id}")))
                        .role(Role::Button)
                        .aria_label(format!(
                            "{hint} · {}",
                            key.source.chars().take(100).collect::<String>()
                        ))
                        .max_w_full()
                        .min_w_0()
                        .cursor_pointer()
                        .when(key.kind != vault::FigureKind::Inline, |el| el.w_full())
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(v) = s
                                .board
                                .as_mut()
                                .filter(|v| std::rc::Rc::ptr_eq(&v.bounds, &scope))
                                && v.viewport_ready()
                                && v.reveal_figure(&id, at, &key, !source)
                            {
                                cx.notify()
                            }
                        }))
                        .child(content);
                    flow = flow.child(button);
                    start = range.end;
                }
                continue;
            }
            let vault::Inline::Picture(pic) = action else {
                continue;
            };
            if start < range.start {
                flow = flow.child(div().min_w_0().max_w_full().child(run(start..range.start)));
            }
            start = range.end;
            let viewport = view.bounds.clone();
            let generation = view.generation.clone();
            let index = Arc::downgrade(&self.v);
            let id = node.id.clone();
            let offset = range.start;
            let pic = pic.clone();
            let image = self.pictures.view_scaled(&pic, view.scale().min(4.));
            let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
            let painted = bounds.clone();
            let hint = self.appearance.language.text(
                "Alt + щелчок · открыть изображение",
                "Alt + click to open image",
            );
            let button = div()
                .id(SharedString::from(format!("canvas-image-{offset}-{id}")))
                .role(Role::Button)
                .aria_label(pic.path.clone())
                .relative()
                .max_w_full()
                .cursor_pointer()
                .when(pic.link.is_some(), |d| {
                    d.tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint).build(w, cx))
                })
                .when(view.preview_mark(&node.id, range.clone()).is_some(), |el| {
                    el.child(div().min_w_0().max_w_full().child(run(range.clone())))
                })
                .child(image)
                .child(
                    canvas(move |b, _, _| painted.set(b), |_, _, _, _| {})
                        .absolute()
                        .inset_0(),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseUpEvent, w, cx| {
                        let Some(v) = s.board.as_mut().filter(|v| {
                            std::rc::Rc::ptr_eq(&v.bounds, &viewport)
                                && Arc::ptr_eq(&generation, &v.generation)
                                && index.ptr_eq(&Arc::downgrade(&s.v))
                        }) else {
                            return;
                        };
                        let Some((origin, _)) = v.drag else { return };
                        let delta = e.position - origin;
                        if delta.x.abs() + delta.y.abs() >= px(5.)
                            || !bounds.get().contains(&origin)
                        {
                            return;
                        }
                        let Some(index) = v.layer_at(e.position - viewport.get().origin, false)
                        else {
                            return;
                        };
                        let n = &v.data.nodes[index];
                        if n.id != id {
                            return;
                        }
                        v.drag = None;
                        v.gesture = None;
                        cx.stop_propagation();
                        if !v.previews.get(&id).is_some_and(|p| {
                            p.visible_spans().any(|(r, a)| {
                                r.start == offset
                                    && matches!(a,vault::Inline::Picture(current) if current==&pic)
                            })
                        }) {
                            return;
                        }
                        if v.stale_card(n, &s.v) {
                            s.status = s
                                .appearance
                                .language
                                .text("Обновите холст", "Refresh Canvas")
                                .into();
                            s.poll_boards(cx);
                            cx.notify();
                            return;
                        }
                        let target = if (!e.modifiers.alt || open::placement_chord(e.modifiers))
                            && let Some(link) = open::Destination::picture_link(v, n, &s.v, &pic)
                        {
                            link
                        } else if s.v.is_board(&pic.path) {
                            open::Destination::Canvas(pic.path.clone())
                        } else {
                            open::Destination::Picture(pic.path.clone())
                        };
                        target.click(s, e.modifiers, w, cx);
                    }),
                );
            flow = flow.child(button);
        }
        if start == part.start {
            return run(part);
        }
        if start < part.end {
            flow = flow.child(div().min_w_0().max_w_full().child(run(start..part.end)))
        }
        flow.into_any_element()
    }

    pub(super) fn card_markdown(
        &self,
        view: &View,
        node: &Node,
        preview: &CardPreview,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.card_blocks(view, node, preview, None, cx)
    }

    fn card_blocks(
        &self,
        view: &View,
        node: &Node,
        preview: &CardPreview,
        excerpt: Option<&vault::board::NoteExcerpt>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let render = |range| self.card_text(view, node, &preview.line, range, cx);
        let scale = view.scale().min(4.);
        let gap = crate::reading::lists::paragraph_gap(colors::tasks(self.appearance.light), 16.);
        let prose = |part: std::ops::Range<usize>| {
            if let Some(gap) = gap
                && preview.line.text[part.clone()].contains('\n')
            {
                let runs = paragraph_runs(&preview.line.text, part.clone());
                if runs.len() > 1 {
                    let extra = (runs.len() - 1) as f32 * (23. + gap) * scale;
                    let content = div()
                        .min_w_0()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(gap * scale))
                        .children(runs.into_iter().map(|range| {
                            div().min_w_0().w_full().flex_none().child(render(range))
                        }));
                    return (content.into_any_element(), extra);
                }
            }
            (render(part), 0.)
        };
        if preview.blocks.is_empty() {
            return prose(0..preview.text.len()).0;
        }
        let selected = view
            .selected_node
            .is_some_and(|i| view.data.nodes.get(i).is_some_and(|n| n.id == node.id))
            && view.multi.is_empty();
        let height = if selected || view.preview_hit(&node.id).is_some() {
            f32::INFINITY
        } else {
            f32::from(view.screen(node).size.height)
        };
        let stroke = rgb(if self.appearance.light {
            0xd6d2df
        } else {
            0x47454f
        });
        let shade = rgb(if self.appearance.light {
            0xf0edf6
        } else {
            0x2d2b34
        });
        let mut stack = div().flex().flex_col().min_w_0().w_full();
        let mut top = 0.;
        // The node clips overflow. Stop laying out rows guaranteed to be
        // below its lower edge, even if none of the cells wrap.
        let light = self.appearance.light;
        let em = 16. * scale;
        let list_style = colors::tasks(light);
        let list_gutter = preview
            .blocks
            .iter()
            .any(|b| b.list_fold().is_some())
            .then(|| list_style.folding_offset(16.).unwrap_or(17.).max(12.) * scale);
        for (index, block) in preview.visible_blocks() {
            // Excerpts retain their original block IDs for search, gestures
            // and folding. Render each exactly once in its owning cell.
            if let Some(e) = excerpt {
                if block.text.start > e.end_byte {
                    break;
                }
                if block.text.start < e.start_byte {
                    continue;
                }
            }
            if preview.cell_at(&block.text).map(|e| e.start_byte) != excerpt.map(|e| e.start_byte) {
                continue;
            }
            let body = block.text.start + block.marker..block.text.end;
            let header = matches!(block.style, CardStyle::Callout(_));
            let owner = if header { Some(index) } else { block.parent };
            if top >= height {
                break;
            }
            let mut item = div().min_w_0().w_full().flex_none();
            let mut line_height = 23.;
            let mut tint = self.accent();
            if let Some(root) = owner
                && let CardStyle::Callout(c) = &preview.blocks[root].style
            {
                tint = callout_color(c.kind, &c.identifier, light);
                let last = c.fold == Some(true)
                    || preview
                        .blocks
                        .get(index + 1)
                        .is_none_or(|b| b.parent != Some(root));
                let mut border =
                    colors::callout_border(light, &c.identifier, tint, 16.).row(header, last);
                border.widths = border.widths.map(|width| width * scale);
                item = border
                    .apply(item.bg(Rgba { a: 0.10, ..tint }).px(px(8. * scale)))
                    .when(header, |el| el.pt(px(5. * scale)))
                    .when(last, |el| el.pb(px(5. * scale)));
            }
            let fold_button = |icon: Div, collapsed: bool, kind: CardFold| {
                let id = node.id.clone();
                let bounds = view.bounds.clone();
                let generation = view.generation.clone();
                let lang = self.appearance.language;
                let label = match (&kind, collapsed) {
                    (CardFold::List, true) => {
                        lang.text("Развернуть пункт списка", "Expand list item")
                    }
                    (CardFold::List, false) => {
                        lang.text("Свернуть пункт списка", "Collapse list item")
                    }
                    (CardFold::Heading(_), true) => {
                        lang.text("Развернуть раздел", "Expand section")
                    }
                    (CardFold::Heading(_), false) => {
                        lang.text("Свернуть раздел", "Collapse section")
                    }
                    (CardFold::Callout(_), true) => {
                        lang.text("Развернуть выноску", "Expand callout")
                    }
                    (CardFold::Callout(_), false) => {
                        lang.text("Свернуть выноску", "Collapse callout")
                    }
                };
                let expected = (kind, collapsed);
                let source = preview.fold_source;
                div()
                    .id(SharedString::from(format!("canvas-fold-{index}-{id}")))
                    .role(Role::Button)
                    .aria_label(format!(
                        "{label} · {}",
                        preview.text[block.text.start + block.marker..block.text.end]
                            .chars()
                            .take(100)
                            .collect::<String>()
                    ))
                    .flex()
                    .items_center()
                    .flex_none()
                    .cursor_pointer()
                    .child(icon)
                    .child(if collapsed { "›" } else { "⌄" })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(v) = s.board.as_mut().filter(|v| {
                            std::rc::Rc::ptr_eq(&v.bounds, &bounds)
                                && Arc::ptr_eq(&v.generation, &generation)
                                && v.previews.get(&id).is_some_and(|card| {
                                    card.fold_source == source
                                        && card.visible_blocks().any(|(i, b)| {
                                            i == index
                                                && b.fold_control().as_ref() == Some(&expected)
                                        })
                                })
                        }) {
                            v.set_card_fold(&id, index, !collapsed);
                            cx.notify();
                        }
                    }))
            };
            match &block.style {
                CardStyle::Callout(c) => {
                    let mut icon = callout_icons::element(c, light, tint, em);
                    if let Some(collapsed) = c.fold {
                        let button =
                            fold_button(icon, collapsed, CardFold::Callout(c.identifier.clone()));
                        icon = div().flex_none().child(button);
                    }
                    item = item
                        .flex()
                        .gap(px(5. * scale))
                        .text_color(tint)
                        .child(icon)
                        .child(div().min_w_0().flex_1().child(render(body)));
                }
                CardStyle::Task { done, line } => {
                    let (done, line) = (*done, *line);
                    let mark = canvas(
                        |_, _, _| (),
                        move |area, _, w, _| task_box::paint(area, light, done, false, em, w),
                    )
                    .flex_none()
                    .size(px(23. * scale));
                    let linked = preview
                        .note_tasks
                        .iter()
                        .find(|(i, _)| *i == index)
                        .map(|(_, task)| task.clone());
                    let mark = if !view.read_only
                        && (linked.is_some()
                            || preview.tasks.get(line).is_some_and(|r| r.done == done))
                    {
                        let id = node.id.clone();
                        let bounds = view.bounds.clone();
                        let generation = view.generation.clone();
                        let label = preview.text[body.clone()]
                            .chars()
                            .take(120)
                            .collect::<String>();
                        let name = if label.is_empty() {
                            self.appearance.language.text("Задача", "Task").to_owned()
                        } else {
                            label
                        };
                        div()
                            .id(SharedString::from(format!("canvas-task-{line}-{id}")))
                            .role(Role::CheckBox)
                            .aria_label(name)
                            .aria_toggled(if done { Toggled::True } else { Toggled::False })
                            .flex_none()
                            .size(px(23. * scale))
                            .cursor_pointer()
                            .child(task_box::icon(done, light, em, None))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |s, _, w, cx| {
                                cx.stop_propagation();
                                if s.board
                                    .as_ref()
                                    .is_some_and(|v| {
                                        std::rc::Rc::ptr_eq(&v.bounds, &bounds)
                                            && Arc::ptr_eq(&v.generation, &generation)
                                            && v.previews.get(&id).is_some_and(|card| {
                                                card.visible_blocks().any(|(i, b)| i == index
                                                    && matches!(b.style, CardStyle::Task { line: l, done: d } if l == line && d == done))
                                            })
                                    })
                                {
                                    if let Some(task) = &linked {
                                        s.click_note_task(id.clone(), task, w, cx);
                                    } else {
                                        s.review_card_task(&id, line, !done, w, cx);
                                    }
                                }
                            }))
                            .into_any_element()
                    } else {
                        mark.into_any_element()
                    };
                    item = item
                        .flex()
                        .child(mark)
                        .child(div().min_w_0().flex_1().child(render(body)));
                }
                CardStyle::Heading(level) => {
                    let size = match level {
                        1 => 26.,
                        2 => 23.,
                        3 => 20.,
                        _ => 17.,
                    };
                    let style = crate::reading::colors::tasks(light);
                    if let Some(gap) = crate::reading::lists::heading_gap(style, 16.) {
                        top += gap * scale;
                        item = item.mt(px(gap * scale));
                    }
                    let size = style.heading_size(*level, 16.).unwrap_or(size);
                    line_height = style
                        .heading_line_height(*level, size)
                        .map_or(size + 7., |ratio| size * ratio);
                    item = crate::reading::lists::heading_text(item, style, *level, 16., size)
                        .text_size(px(size * scale))
                        .line_height(px(line_height * scale));
                    if let Some((kind @ CardFold::Heading(_), closed)) = block.fold_control() {
                        let width = style.folding_offset(16.).unwrap_or(17.).max(12.) * scale;
                        let toggle = fold_button(div(), closed, kind)
                            .justify_center()
                            .w(px(width))
                            .h(px(line_height * scale))
                            .text_size(px(em))
                            .text_color(colors::list_marker(light, closed));
                        item = item
                            .flex()
                            .items_start()
                            .child(toggle)
                            .child(div().min_w_0().flex_1().child(render(body)));
                    } else {
                        item = item.child(render(body));
                    }
                }
                CardStyle::Code(code) => {
                    let preview_only = self.workspace.bases
                        && view.inline_base_ready(block)
                        && view.preview_mark(&node.id, block.text.clone()).is_none();
                    let content = if preview_only {
                        None
                    } else if code.info.diagram {
                        Some(render(block.text.clone()))
                    } else {
                        let text = block.displayed(&preview.text);
                        let mark = view.preview_mark(
                            &node.id,
                            block.text.start..block.text.start + text.len(),
                        );
                        let label =
                            StyledText::new(text.to_owned()).with_highlights(combine_highlights(
                                syntax::styles(Some(&code.info), text, 0, light),
                                mark.clone().into_iter().map(|r| {
                                    (
                                        r,
                                        HighlightStyle {
                                            background_color: Some(
                                                colors::color(
                                                    light,
                                                    "--text-selection",
                                                    self.accent().opacity(0.38),
                                                )
                                                .into(),
                                            ),
                                            ..Default::default()
                                        },
                                    )
                                }),
                            ));
                        view.track_preview(&label, mark);
                        Some(label.into_any_element())
                    };
                    item = item
                        .bg(colors::color(light, "--code-background", shade))
                        .when_some(colors::get(light, "--code-normal"), |el, c| {
                            el.text_color(c)
                        })
                        .rounded_sm()
                        .p(px(6. * scale))
                        .child(self.card_code_header(view, node, index, code, cx))
                        .when_some(content, |item, content| {
                            item.child(view.code_body(
                                node,
                                index,
                                block.displayed(&preview.text),
                                content,
                                cx,
                            ))
                        });
                }
                CardStyle::Paragraph | CardStyle::Illustrated => {
                    if body.is_empty() {
                        item = item.h(px(line_height * scale));
                    } else if matches!(block.style, CardStyle::Paragraph)
                        && owner.is_none()
                        && block.list_depth == 0
                        && block.quote_depth == 0
                    {
                        let (content, extra) = prose(body);
                        item = item.child(content);
                        top += extra;
                    } else {
                        item = item.child(render(body));
                    }
                }
                CardStyle::Table {
                    header,
                    alternate,
                    align,
                    cells,
                    object_columns,
                } => {
                    let palette = colors::TablePalette::resolve(*header, *alternate, |name| {
                        colors::get(light, name)
                    });
                    let stroke = palette.border.unwrap_or(stroke);
                    item = item
                        .when_some(palette.text, |el, color| el.text_color(color))
                        .flex()
                        .border_l_1()
                        .border_b_1()
                        .border_color(stroke)
                        .when(*header, |d| {
                            d.border_t_1().bg(shade).font_weight(FontWeight::SEMIBOLD)
                        });
                    let mut extra = 0.0_f32;
                    for (col, (range, alignment)) in cells.iter().zip(align.iter()).enumerate() {
                        let mut cell = div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .min_h(px(line_height * scale))
                            .when_some(palette.cell(col), |el, color| el.bg(color))
                            .border_r_1()
                            .border_color(stroke)
                            .px(px(5. * scale))
                            .py(px(2. * scale));
                        if !range.is_empty() {
                            let line = div()
                                .flex()
                                .min_w_0()
                                .w_full()
                                .flex_none()
                                .when(*alignment == ColumnAlignment::Right, |d| d.justify_end())
                                .when(*alignment == ColumnAlignment::Center, |d| {
                                    d.justify_center()
                                })
                                .child(div().min_w_0().max_w_full().child(render(range.clone())));
                            cell = cell.child(line);
                        }
                        let mut added = 0.;
                        let mut notes = preview
                            .excerpts
                            .iter()
                            .filter(|e| e.table_block == Some(index) && e.column == Some(col))
                            .peekable();
                        let documents = block.visible_objects();
                        for slot in 0..=documents.len() {
                            while let Some(child) = notes.next_if(|e| e.before_slot == Some(slot)) {
                                cell =
                                    cell.child(div().flex_none().w_full().min_w_0().child(
                                        self.card_blocks(view, node, preview, Some(child), cx),
                                    ));
                            }
                            if object_columns.get(slot) == Some(&col)
                                && let Some(object) = documents.get(slot)
                                && let Some((element, h)) =
                                    self.canvas_document(view, node, index, slot, object, scale, cx)
                            {
                                cell =
                                    cell.child(self.document_button(
                                        view, node, index, slot, object, element, cx,
                                    ));
                                added += h;
                            }
                        }
                        extra = extra.max(added);
                        item = item.child(cell);
                    }
                    top += extra;
                }
            }
            top += line_height * scale;
            // The enclosing table already carries its own indentation.
            // Draw only the levels added inside the current cell.
            let outer = excerpt.map_or(0, |e| e.depth - 1);
            let levels = preview
                .excerpt_at(&block.text)
                .map_or(0, |e| e.depth.saturating_sub(outer));
            let task = matches!(block.style, CardStyle::Task { .. });
            let spacing = if block.list_depth > 0 && (block.list_marker.is_some() || task) {
                crate::reading::lists::spacing(list_style, 16.) * scale
            } else {
                0.
            };
            top += spacing;
            let indent = |mut row: Div, first: bool| {
                if block.list_depth > 0 {
                    let step = crate::reading::lists::step(list_style, 16., 23.) * scale;
                    let depth = block.list_depth.saturating_sub(1).min(16);
                    let mut group = div()
                        .flex()
                        .flex_none()
                        .min_w_0()
                        .w_full()
                        .items_start()
                        .pl(px(step * depth as f32))
                        .when(first && spacing > 0., |el| el.mt(px(spacing)));
                    if self.workspace.show_indent_guides() && depth > 0 && step > 0. {
                        let ink = colors::color(
                            light,
                            "--indentation-guide-color",
                            rgba(if light { 0x00000022 } else { 0xffffff24 }),
                        );
                        group = group.relative().child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, w, _| {
                                    for i in 0..depth {
                                        let x = bounds.left()
                                            + px(
                                                list_gutter.unwrap_or(0.) + step * (i as f32 + 0.5)
                                            );
                                        w.paint_quad(fill(
                                            Bounds::new(
                                                point(x, bounds.top()),
                                                size(px(scale.max(1.)), bounds.size.height),
                                            ),
                                            ink,
                                        ));
                                    }
                                },
                            )
                            .absolute()
                            .inset_0(),
                        );
                    }
                    if let Some(width) = list_gutter {
                        let mut gutter = div().flex_none().flex().justify_center().w(px(width));
                        if first && let Some(closed) = block.list_fold() {
                            gutter = gutter.child(
                                fold_button(div(), closed, CardFold::List)
                                    .justify_center()
                                    .w_full()
                                    .h(px(23. * scale))
                                    .text_color(colors::list_marker(light, closed)),
                            );
                        }
                        group = group.child(gutter);
                    }
                    if !task || !first {
                        let layout = vault::ReadingLayout {
                            list_depth: block.list_depth,
                            marker: if first { block.list_marker } else { None },
                            folded: block.list_fold() == Some(true),
                            ..Default::default()
                        };
                        group = group.child(crate::reading::lists::scaled_marker(
                            layout, light, 16, scale,
                        ));
                    }
                    row = group.child(div().flex_1().min_w_0().child(row));
                }
                if block.quote_depth > 0 {
                    let mut style = colors::quote(light, 16., self.accent());
                    style.width *= scale;
                    row = style.wrap(row, block.quote_depth, scale);
                }
                for _ in 0..levels {
                    row = div()
                        .min_w_0()
                        .w_full()
                        .flex_none()
                        .border_l(px((2. * scale).max(1.)))
                        .border_color(stroke)
                        .pl(px(7. * scale))
                        .child(row);
                }
                row
            };
            stack = stack.child(indent(item, true));
            if matches!(block.style, CardStyle::Table { .. }) {
                continue;
            }
            for (slot, object) in block.visible_objects().iter().enumerate() {
                if top >= height {
                    break;
                }
                if let Some((element, h)) =
                    self.canvas_document(view, node, index, slot, object, scale, cx)
                {
                    let button = self.document_button(view, node, index, slot, object, element, cx);
                    stack = stack.child(indent(
                        div().min_w_0().w_full().flex_none().child(button),
                        false,
                    ));
                    top += h;
                }
            }
        }
        stack.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn paragraph_runs_keep_absolute_card_offsets() {
        let text = "вне\n\nпервая\nещё\n\n \nвторая 🧭\n\n";
        let start = text.find("первая").unwrap();
        let runs = super::paragraph_runs(text, start..text.len());
        assert_eq!(runs.len(), 2);
        assert_eq!(&text[runs[0].clone()], "первая\nещё");
        assert_eq!(&text[runs[1].clone()], "вторая 🧭\n\n");
    }
}
