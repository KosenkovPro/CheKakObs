use super::*;
use std::collections::HashMap;

pub(super) const PAGE: usize = 4;
pub(super) struct Connections {
    rows: Vec<Vec<(usize, usize)>>,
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
                rows[a].push((edge, source));
                rows[b].push((edge, source));
            }
        }
        Ok(Self { rows, reverse })
    }
}

pub(super) enum Source {
    Markdown(vault::SearchHit),
    Card(String, String, Option<(u32, u32, std::ops::Range<usize>)>),
}

impl Source {
    pub(super) fn open(
        self,
        path: String,
        desk: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        if desk.jump_busy(cx) || desk.mcp_dialog_open() {
            return Err("Workspace busy");
        }
        match self {
            Self::Markdown(hit) if desk.v.contains_note(&path) => desk.open_hit(path, hit, w, cx),
            Self::Card(id, revision, location)
                if desk.workspace.canvas && desk.v.is_board(&path) =>
            {
                desk.reveal_saved_object(
                    path,
                    vault::CanvasMatch::Node(id),
                    revision,
                    location,
                    w,
                    cx,
                )
            }
            _ => return Err("Source unavailable. Check the Canvas module or refresh the graph."),
        }
        Ok(())
    }
}

impl Graph {
    pub(super) fn connections(&self) -> &[(usize, usize)] {
        self.focused
            .and_then(|i| self.applied.as_ref()?.connections.rows.get(i))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(super) fn source_at(&self, position: usize) -> Option<(String, Source)> {
        let &(_, source) = self.connections().get(position)?;
        let index = self.index.as_ref()?;
        let link = index.links.get(source)?;
        let origin = if let Some((id, revision)) = link.source_card() {
            Source::Card(id.to_owned(), revision.to_owned(), link.card_location())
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
        for (pos, &(edge, source)) in rows.iter().enumerate().take(end).skip(offset) {
            let (a, b, _) = g.layout.edges[edge];
            let outgoing = a == focus;
            let other = if outgoing { b } else { a };
            let link = &index.links[source];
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
            let caption = link
                .source_row()
                .map(|row| format!("{} {} ↗", lang.text("Строка", "Line"), row + 1))
                .or_else(|| {
                    (self.workspace.canvas && link.source_card().is_some()).then(|| {
                        match link.card_location() {
                            Some((row, column, _)) => {
                                format!(
                                    "{} · {}:{} ↗",
                                    lang.text("Карточка", "Card"),
                                    row + 1,
                                    column + 1
                                )
                            }
                            None => lang.text("Карточка ↗", "Card ↗").to_owned(),
                        }
                    })
                });
            if let Some(caption) = caption {
                let label = format!("{} · {}", index.nodes[link.from].path, caption);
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
                        .on_click(cx.listener(move |s, _, w, cx| {
                            let Some(g) = s.graph.as_ref().filter(|g| check(g, cx)) else {
                                return;
                            };
                            let Some((path, hit)) = g.source_at(pos) else {
                                return;
                            };
                            if let Some(host) = &s.graph_host {
                                host.route(
                                    move |owner, w, cx| {
                                        let _ = hit.open(path, owner, w, cx);
                                    },
                                    cx,
                                );
                            } else {
                                let _ = hit.open(path, s, w, cx);
                            }
                        })),
                );
            }
            list = list.child(line);
        }
        Some(list)
    }
}
