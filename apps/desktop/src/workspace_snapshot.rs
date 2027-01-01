//! Only expose tab metadata. Layouts also contain search terms, history and web URLs.
use crate::saved_tabs::{Owner, slots};
use serde_json::{Value, json};
use vault::Layout;

pub(crate) const MAX_REPLY: usize = 8 * 1024 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) enum Reply {
    Closed,
    Unavailable,
    Selected { path: String, view: Option<usize> },
    Tabs { area: String, rows: Vec<Tab> },
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Tab {
    pub(crate) area: String,
    pub(crate) kind: String,
    pub(crate) path: Option<String>,
    pub(crate) details: Value,
}

pub(crate) fn tabs(data: &Layout) -> Vec<Tab> {
    let mut rows = Vec::new();
    let documents = slots(data);
    let active = data.active_group();
    let graphs: Vec<_> = crate::saved_tabs::group_graphs(data).collect();
    let selected_groups: std::collections::BTreeSet<_> = graphs
        .iter()
        .filter(|g| g.selected)
        .map(|g| g.group)
        .chain(data.pages.iter().filter(|p| p.selected).map(|p| p.group))
        .collect();
    // In the active group, page headers follow files at the last note rank,
    // before trailing empty slots. Other groups append pages before graphs.
    let notes = documents
        .iter()
        .filter(|s| s.owner == Owner::Group(1) && s.kind == "note")
        .count();
    let trailing = data
        .empty_tabs
        .len()
        .saturating_sub(data.empty_slots.tail(notes));
    let first_trailing = trailing.checked_sub(1).and_then(|n| {
        documents
            .iter()
            .rev()
            .filter(|s| s.owner == Owner::Group(1) && !matches!(s.kind, "note" | "file"))
            .nth(n)
            .map(|s| s.position)
    });
    let mut insert_at = 0;
    for t in documents {
        let area = match t.owner {
            Owner::Group(n) => {
                if t.kind == "file" && data.detached_file_slot(&t.path, n - 1) {
                    continue;
                }
                if n == 1 && first_trailing.is_none_or(|position| t.position < position) {
                    insert_at = rows.len() + 1;
                }
                format!("group-{}", t.visual.unwrap_or(n))
            }
            Owner::Window(n) => format!("window-{n}"),
            Owner::Blank(n) => format!("blank-window-{n}"),
            Owner::File(n) => format!("file-window-{n}"),
        };
        let kind = match t.kind {
            "note" => "markdown",
            "file" => file_kind(&t.path),
            k => k,
        };
        let selected = t.selected
            && !t
                .visual
                .is_some_and(|group| selected_groups.contains(&group));
        rows.push(Tab{area,kind:kind.into(),path:(!t.path.is_empty()).then_some(t.path),
            details:json!({"selected":selected,"pinned":t.pinned,"stacked":t.stacked,"reading":t.reading})});
    }
    for (i, (path, state)) in data.media_windows.iter().enumerate() {
        rows.push(Tab {
            area: format!("media-window-{}", i + 1),
            kind: "media".into(),
            path: Some(path.clone()),
            details: json!({"selected":true,"fragment":state.audio_segment,"resumeMs":state.audio_position.map(vault::AudioPosition::milliseconds),"zoomMilli":state.zoom_milli}),
        });
    }
    let mut active_pages = Vec::new();
    for p in &data.pages {
        let page = Tab {
            area: format!("group-{}", p.group),
            kind: p.kind().into(),
            path: p.video_time.as_ref().map(|_| p.target.clone()),
            details: json!({"selected":p.selected,"pinned":p.pinned,"fragment":p.video_time}),
        };
        if p.group == active {
            active_pages.push(page)
        } else {
            rows.push(page)
        }
    }
    rows.splice(insert_at..insert_at, active_pages);
    for graph in graphs {
        rows.push(Tab {
            area: format!("group-{}", graph.group),
            kind: "graph".into(),
            path: None,
            details: json!({"selected":graph.selected,"pinned":graph.state.tab_pinned}),
        });
    }
    for (i, window) in data.graph_windows.iter().enumerate() {
        rows.push(Tab {
            area: format!("graph-window-{}", i + 1),
            kind: "graph".into(),
            path: None,
            details: json!({"selected":true,"pinned":window.graph.tab_pinned}),
        });
    }
    fn order(area: &str) -> (bool, &str, usize) {
        let (kind, index) = area.rsplit_once('-').unwrap_or((area, "0"));
        (kind != "group", kind, index.parse().unwrap_or(0))
    }
    rows.sort_by(|a, b| order(&a.area).cmp(&order(&b.area)));
    rows
}

fn file_kind(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "canvas" => "canvas",
        "base" => "bases",
        "pdf" => "pdf",
        _ => "file",
    }
}
