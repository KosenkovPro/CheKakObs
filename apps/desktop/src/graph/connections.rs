use super::*;
use crate::search_panel::{SearchOpen, SearchPlace};
use std::collections::HashMap;

pub(super) fn placement(editor: Option<&str>) -> Option<SearchOpen> {
    Some(match editor {
        None => SearchOpen::Current,
        Some("tab") => SearchOpen::Duplicate,
        Some("right") => SearchOpen::split(false),
        Some("down") => SearchOpen::split(true),
        Some("new") => SearchOpen::WINDOW,
        _ => return None,
    })
}

fn placement_tip(lang: vault::UiLanguage, editors: &[&str]) -> String {
    let primary = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };
    let mut text = String::new();
    for key in editors {
        let (keys, title) = match *key {
            "right" => ("+Alt", lang.text("Справа", "Right")),
            "down" => ("+Alt+Shift", lang.text("Снизу", "Below")),
            "new" => ("+Shift", lang.text("Новое окно", "New window")),
            "tab" => ("", lang.text("Вкладка", "Tab")),
            _ => continue,
        };
        text.push_str(&format!("\n{primary}{keys} · {title}"));
    }
    text
}

pub(super) const PAGE: usize = 4;
pub(super) struct Connections {
    rows: Vec<Vec<(usize, usize, usize)>>,
    // The reverse edge in the filtered layout. Store index + 1 so zero means absent.
    reverse: Vec<usize>,
}

impl Connections {
    pub(super) fn has_links(&self, index: usize) -> bool {
        self.rows.get(index).is_some_and(|links| !links.is_empty())
    }

    pub(super) fn reverse(&self, edge: usize) -> Option<usize> {
        self.reverse.get(edge)?.checked_sub(1)
    }

    // Match the exact directed edges retained by local depth and visibility filters.
    pub(super) fn build(
        index: &Index,
        layout: &Layout,
        cancel: impl Fn() -> bool,
    ) -> vault::Result<Self> {
        let mut rows = vec![vec![]; layout.nodes.len()];
        let mut reverse = vec![0; layout.edges.len()];
        if layout.edges.is_empty() {
            return Ok(Self { rows, reverse });
        }
        let mut visible: HashMap<_, usize> = HashMap::with_capacity(layout.edges.len());
        for (i, &(a, b, _)) in layout.edges.iter().enumerate() {
            if i % 4096 == 0 && cancel() {
                return Err("Graph cancelled".into());
            }
            let (from, to) = (layout.nodes[a].id, layout.nodes[b].id);
            if from != to
                && let Some(&j) = visible.get(&(to, from))
            {
                reverse[i] = j + 1;
                reverse[j] = i + 1;
            }
            visible.insert((from, to), i);
        }
        for (source, link) in index.links.iter().enumerate() {
            if source % 4096 == 0 && cancel() {
                return Err("Graph cancelled".into());
            }
            if let Some(&edge) = visible.get(&(link.from, link.to)) {
                let (a, b, _) = layout.edges[edge];
                for occurrence in 0..index.source_count(source) {
                    if occurrence > 0 && occurrence % 4096 == 0 && cancel() {
                        return Err("Graph cancelled".into());
                    }
                    rows[a].push((edge, source, occurrence));
                    if a != b {
                        rows[b].push((edge, source, occurrence));
                    }
                }
            }
        }
        Ok(Self { rows, reverse })
    }
}

pub(super) enum Source {
    Markdown(vault::SearchHit),
    Canvas(
        vault::CanvasMatch,
        String,
        Option<(u32, u32, std::ops::Range<usize>)>,
    ),
}

impl Source {
    pub(super) fn open(
        self,
        path: String,
        opening: SearchOpen,
        desk: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        let lang = desk.appearance.language;
        if desk.jump_busy(cx) || desk.mcp_dialog_open() {
            return Err(lang.text("Завершите текущее действие", "Workspace busy"));
        }
        match self {
            Self::Markdown(hit) if desk.v.contains_note(&path) => match opening {
                SearchOpen::Current => desk.open_hit(path, hit, w, cx),
                SearchOpen::Duplicate => desk.duplicate_search_hit(path, hit, w, cx),
                SearchOpen::Place(place) => {
                    let group = Arc::downgrade(&desk.main_links[0].group);
                    let task =
                        crate::search_navigation::WindowHit::start(desk, path.clone(), hit, cx);
                    desk.defer_hit(task, w, cx, move |checked, d, w, cx| {
                        if !group.ptr_eq(&Arc::downgrade(&d.main_links[0].group))
                            || d.mcp_dialog_open()
                        {
                            return;
                        }
                        if let Err(message) =
                            d.place_search_result(&path, place, Some(checked), w, cx)
                        {
                            d.status = message;
                        }
                        cx.notify();
                    });
                }
            },
            Self::Canvas(target, revision, location)
                if desk.workspace.canvas && desk.v.is_board(&path) =>
            {
                let available = match opening {
                    SearchOpen::Current => true,
                    SearchOpen::Duplicate => desk.can_open_document_tab(&path),
                    SearchOpen::Place(SearchPlace::Split { .. }) => {
                        desk.can_split_quick_file(&path)
                    }
                    SearchOpen::WINDOW => desk.can_window_document(vault::FileKind::Canvas, &path),
                };
                if !available {
                    return Err(lang.text(
                        "Холст недоступен для этого размещения",
                        "Canvas destination unavailable",
                    ));
                }
                desk.place_saved_object(path, target, revision, location, opening, w, cx);
            }
            _ => {
                return Err(lang.text(
                    "Источник недоступен. Проверьте модуль холста или обновите граф",
                    "Source unavailable. Check the Canvas module or refresh the graph.",
                ));
            }
        }
        Ok(())
    }
}

pub(super) struct Choices {
    index: Arc<Index>,
    source: usize,
}

impl Choices {
    pub(super) fn open(
        self,
        opening: SearchOpen,
        d: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<usize, &'static str> {
        let lang = d.appearance.language;
        if d.jump_busy(cx) || d.mcp_dialog_open() || d.picker.is_some() {
            return Err(lang.text("Завершите текущее действие", "Finish the current operation"));
        }
        let link = &self.index.links[self.source];
        let from = &self.index.nodes[link.from].path;
        let witness = &self.index.nodes[link.to].path;
        let candidates = self.index.link_candidates(self.source);
        let paths = d.v.navigation_paths(from, &link.raw);
        // Notes may put a sibling first. Every other entry remains in the
        // sorted order of the index. Never fall through to a single target.
        if paths.len() < 2
            || paths.len() != candidates.len()
            || paths.first() != Some(witness)
            || !paths[1..].iter().map(String::as_str).eq(candidates
                .iter()
                .map(|p| p.as_ref())
                .filter(|p| *p != witness.as_str()))
            || !(d.v.contains_note(from) || d.v.is_board(from))
        {
            return Err(lang.text(
                "Совпадения изменились. Обновите граф",
                "Matches changed. Refresh the graph",
            ));
        }
        let (beside, split_link, detached) = if opening == SearchOpen::Current {
            (false, None, false)
        } else {
            let places = d.link_places(from, &link.raw);
            match opening {
                SearchOpen::Duplicate if places.beside => (true, None, false),
                SearchOpen::Place(SearchPlace::Split { down }) if places.split => {
                    (false, Some(down), false)
                }
                SearchOpen::Place(SearchPlace::Window) if places.window => (false, None, true),
                _ => {
                    return Err(lang.text(
                        "Размещение недоступно для этих целей",
                        "Placement unavailable for these targets",
                    ));
                }
            }
        };
        let count = paths.len();
        d.start_picker(
            crate::picker::Mode::Links {
                from: from.clone(),
                link: link.raw.clone(),
                paths,
                beside,
                split_link,
                detached,
            },
            w,
            cx,
        );
        if d.picker.is_none() {
            return Err(lang.text("Не удалось открыть список", "Cannot open the picker"));
        }
        w.activate_window();
        Ok(count)
    }
}

impl Graph {
    pub(super) fn choices_at(&self, position: usize) -> Option<Choices> {
        let &(_, source, _) = self.connections().get(position)?;
        let index = self.index.as_ref()?;
        (index.link_candidates(source).len() > 1).then(|| Choices {
            index: index.clone(),
            source,
        })
    }

    pub(super) fn connections(&self) -> &[(usize, usize, usize)] {
        self.focused
            .and_then(|i| self.applied.as_ref()?.connections.rows.get(i))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(super) fn source_at(&self, position: usize) -> Option<(String, Source)> {
        let &(_, source, occurrence) = self.connections().get(position)?;
        let index = self.index.as_ref()?;
        let link = index.source_at(source, occurrence)?;
        let origin = if let Some((id, revision)) = link.source_card() {
            Source::Canvas(
                vault::CanvasMatch::Node(id.to_owned()),
                revision.to_owned(),
                link.canvas_location(),
            )
        } else if let Some((id, revision)) = link.source_edge() {
            Source::Canvas(
                vault::CanvasMatch::Edge(id.to_owned()),
                revision.to_owned(),
                link.canvas_location(),
            )
        } else {
            Source::Markdown(link.source_hit()?)
        };
        Some((index.nodes[link.from].path.clone(), origin))
    }
}

impl Desk {
    pub(super) fn graph_links(&self, g: &Graph, cx: &Context<Self>) -> Option<Div> {
        let focus = g.focused?;
        let index = g.index.as_ref()?;
        let rows = g.connections();
        if rows.is_empty() || g.error.is_some() || g.loading {
            return None;
        }
        let lang = self.appearance.language;
        let hover = self.chrome_hover();
        let start = g.link_offset;
        let files = navigation::Files::for_graph(self, cx);
        let button = |id: &'static str, text: String, dest: Option<usize>| {
            let job = Arc::downgrade(&g.cancel);
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(text.clone())
                .cursor_pointer()
                .rounded_md()
                .px_2()
                .py_1()
                .hover(move |d| d.bg(hover))
                .child(text)
                .on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(g) = s.graph.as_mut()
                        && g.focused == Some(focus)
                        && job.ptr_eq(&Arc::downgrade(&g.cancel))
                        && !g.busy(cx)
                        && g.link_offset == start
                    {
                        g.link_offset = dest;
                        cx.notify();
                    }
                }))
        };
        let mut header = div()
            .flex()
            .items_center()
            .text_color(self.accent())
            .child(button(
                "graph-links",
                format!(
                    "{} {} · {}",
                    if start.is_some() { "▾" } else { "▸" },
                    lang.text("Ссылки", "Links"),
                    rows.len()
                ),
                if start.is_some() { None } else { Some(0) },
            ));
        let mut list = div().flex().flex_col().px_3().text_xs();
        let Some(offset) = start else {
            return Some(list.child(header));
        };
        let end = (offset + PAGE).min(rows.len());
        header =
            header
                .child(div().flex_1())
                .child(format!("{}–{} / {}", offset + 1, end, rows.len()));
        if offset > 0 {
            header = header.child(button(
                "graph-links-prev",
                lang.text("Назад", "Previous").into(),
                Some(offset.saturating_sub(PAGE)),
            ));
        }
        if end < rows.len() {
            header = header.child(button(
                "graph-links-next",
                lang.text("Далее", "Next").into(),
                Some(end),
            ));
        }
        list = list.child(header);
        for (pos, &(edge, source, occurrence)) in rows.iter().enumerate().take(end).skip(offset) {
            let (a, b, _) = g.layout.edges[edge];
            let outgoing = a == focus;
            let other = if outgoing { b } else { a };
            let link = index.source_at(source, occurrence)?;
            let path = &index.nodes[g.layout.nodes[other].id].path;
            let reverse = g.applied.as_ref()?.connections.reverse(edge);
            let direction = if outgoing { "→" } else { "←" };
            let mut title = format!("{direction} {path}");
            let mut detail = format!(
                "{} → {} · {}",
                index.nodes[link.from].path, index.nodes[link.to].path, link.raw
            );
            if let Some(other_edge) = reverse {
                let count = g.layout.edges[other_edge].2;
                title = format!("{direction} · ↔ {path}");
                detail.push_str(&format!(
                    " · {} {count}",
                    lang.text("Ссылок в обратную сторону", "Reverse links")
                ));
            }
            let count = index.source_count(source);
            if count > 1 {
                title.push_str(&format!(" · {}/{}", occurrence + 1, count));
                detail.push_str(&format!(
                    " · {} {}/{}",
                    lang.text("Совпадение", "Occurrence"),
                    occurrence + 1,
                    count
                ));
            }
            let emphasized = g.highlight != vault::GraphHighlight::Both
                && g.highlight.includes(g.highlight_center(), a, b);
            let job = Arc::downgrade(&g.cancel);
            let check = move |g: &Graph, cx: &App| {
                g.focused == Some(focus)
                    && g.link_offset == start
                    && job.ptr_eq(&Arc::downgrade(&g.cancel))
                    && !g.busy(cx)
                    && !g.playing()
            };
            let select = check.clone();
            let mut line = div().flex().items_center().gap_1().min_w_0().child(
                div()
                    .id(("graph-neighbor", pos))
                    .role(Role::Button)
                    .aria_label(detail.clone())
                    .when(emphasized, |d| d.text_color(self.accent()))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .hover(move |d| d.bg(hover))
                    .child(title)
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(detail.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(g) = s.graph.as_mut()
                            && select(g, cx)
                        {
                            g.focused = Some(other);
                            g.hover = None;
                            g.link_offset = Some(0);
                            cx.notify();
                        }
                    })),
            );
            let candidates = index.link_candidates(source);
            if candidates.len() > 1 {
                let verify = check.clone();
                let mut hint = format!(
                    "{} · {}",
                    lang.text("Выбрать цель ссылки", "Choose link target"),
                    candidates.len()
                );
                for path in candidates.iter().take(5) {
                    hint.push('\n');
                    hint.push_str(path);
                }
                if candidates.len() > 5 {
                    hint.push_str("\n…");
                }
                if let Some(files) = &files {
                    hint.push_str(&placement_tip(lang, &files.choice_editors(candidates)));
                }
                line = line.child(
                    div()
                        .id(("graph-choices", pos))
                        .role(Role::Button)
                        .aria_label(hint.clone())
                        .cursor_pointer()
                        .flex_none()
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .text_color(self.accent())
                        .hover(move |d| d.bg(hover))
                        .child(format!("? ×{}", candidates.len()))
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                            let opening = SearchOpen::from_modifiers(event.modifiers());
                            let Some(choices) = s
                                .graph
                                .as_ref()
                                .filter(|g| verify(g, cx))
                                .and_then(|g| g.choices_at(pos))
                            else {
                                return;
                            };
                            let open =
                                move |d: &mut Desk, w: &mut Window, cx: &mut Context<Desk>| {
                                    if let Err(message) = choices.open(opening, d, w, cx) {
                                        d.status = message.into();
                                        cx.notify();
                                    }
                                };
                            if let Some(host) = &s.graph_host {
                                host.route(open, cx);
                            } else {
                                open(s, w, cx);
                            }
                        })),
                );
            }
            let caption = link
                .source_row()
                .map(|row| format!("{} {} ↗", lang.text("Строка", "Line"), row + 1))
                .or_else(|| {
                    (self.workspace.canvas && link.has_canvas_source()).then(|| {
                        let label = if link.source_edge().is_some() {
                            lang.text("Связь", "Edge")
                        } else {
                            lang.text("Карточка", "Card")
                        };
                        match link.canvas_location() {
                            Some((row, column, _)) => {
                                format!("{label} · {}:{} ↗", row + 1, column + 1)
                            }
                            None => format!("{label} ↗"),
                        }
                    })
                });
            if let Some(caption) = caption {
                let label = format!(
                    "{} · {}{}",
                    index.nodes[link.from].path,
                    caption,
                    files
                        .as_ref()
                        .map(|files| placement_tip(
                            lang,
                            &files.source_editors(&index.nodes[link.from].path)
                        ))
                        .unwrap_or_default()
                );
                line = line.child(
                    div()
                        .id(("graph-origin", pos))
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .flex_none()
                        .cursor_pointer()
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .text_color(self.accent())
                        .hover(move |d| d.bg(hover))
                        .child(caption)
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                            let Some(g) = s.graph.as_ref().filter(|g| check(g, cx)) else {
                                return;
                            };
                            let Some((path, hit)) = g.source_at(pos) else {
                                return;
                            };
                            let opening = SearchOpen::from_modifiers(event.modifiers());
                            let open =
                                move |d: &mut Desk, w: &mut Window, cx: &mut Context<Desk>| {
                                    if let Err(message) = hit.open(path, opening, d, w, cx) {
                                        d.status = message.into();
                                        cx.notify();
                                    }
                                };
                            if let Some(host) = &s.graph_host {
                                host.route(open, cx)
                            } else {
                                open(s, w, cx)
                            }
                        })),
                );
            }
            list = list.child(line);
        }
        Some(list)
    }
}
