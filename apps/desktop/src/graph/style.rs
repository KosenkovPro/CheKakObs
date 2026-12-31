use super::*;
use crate::tree_style::hex;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub(crate) struct Style {
    pub(super) text: Rgba,
    pub(super) hot_text: Rgba,
    line: Rgba,
    dim_line: Rgba,
    node: Rgba,
    missing: Rgba,
    tag: Rgba,
    attachment: Rgba,
    canvas: Rgba,
    focus: Rgba,
    pub(super) pin: Rgba,
    pub(super) width: f32,
}

impl Style {
    pub(crate) fn resolve(a: &vault::Appearance) -> Self {
        let light = a.light;
        let get = |key| a.theme_colors.get(light, key).map(rgba);
        let pair = |day, night| rgb(if light { day } else { night });
        let accent = get("--text-accent")
            .unwrap_or_else(|| rgb(accent::themed(a).text[usize::from(!light)]));
        let text = get("--graph-text");
        let line = get("--graph-line");
        let file = get("--graph-node-attachment");
        Self {
            text: text.unwrap_or(pair(0x353538, 0xcacacd)),
            hot_text: text.unwrap_or(pair(0x353538, 0xffffff)),
            line: line.unwrap_or(pair(0xc8c8cc, 0x48484c)),
            dim_line: line
                .map(|mut c| {
                    c.a *= 0.36;
                    c
                })
                .unwrap_or(pair(0xe9e9eb, 0x303034)),
            node: get("--graph-node").unwrap_or(pair(0x66666b, 0xb3b3b8)),
            missing: get("--graph-node-unresolved").unwrap_or(pair(0xb0b0b4, 0x646469)),
            tag: get("--graph-node-tag").unwrap_or(pair(0x208377, 0x68dccc)),
            attachment: file.unwrap_or(pair(0x3479ac, 0x83b9ef)),
            canvas: file.unwrap_or(pair(0xa6691b, 0xf2bc74)),
            focus: get("--graph-node-focused").unwrap_or(accent),
            pin: get("--background-primary").unwrap_or(pair(0xffffff, 0x19191c)),
            width: a.theme_colors.tasks(light).graph_width(),
        }
    }

    pub(crate) fn describe(self) -> Value {
        json!({"controlsWidthPx":self.width,"text":hex(self.text),"activeText":hex(self.hot_text),
        "line":hex(self.line),"dimLine":hex(self.dim_line),"node":hex(self.node),
        "unresolved":hex(self.missing),"tag":hex(self.tag),"attachment":hex(self.attachment),
        "canvas":hex(self.canvas),"focused":hex(self.focus),"pin":hex(self.pin)})
    }

    pub(super) fn edge(self, active: bool, dim: bool) -> Rgba {
        if active {
            self.focus
        } else if dim {
            self.dim_line
        } else {
            self.line
        }
    }

    pub(super) fn node_color(self, kind: Kind, group: Option<u32>, hot: bool, dim: bool) -> Rgba {
        if hot {
            return self.focus;
        }
        let mut color = group.map(rgb).unwrap_or(match kind {
            Kind::Note => self.node,
            Kind::Missing => self.missing,
            Kind::Tag => self.tag,
            Kind::Canvas => self.canvas,
            Kind::Attachment => self.attachment,
        });
        if dim {
            color.a *= 0.36;
        }
        color
    }

    pub(crate) fn sample(self, lang: vault::UiLanguage) -> Div {
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .p_2()
            .text_xs()
            .text_color(self.text)
            .child(format!(
                "{} · {} px",
                lang.text("Граф", "Graph"),
                self.width.round()
            ));
        for (color, label) in [
            (self.node, lang.text("Заметка", "Note")),
            (self.focus, lang.text("Фокус", "Focus")),
            (self.tag, lang.text("Тег", "Tag")),
            (self.missing, lang.text("Нет файла", "Missing")),
            (self.attachment, lang.text("Вложение", "Attachment")),
            (self.canvas, "Canvas"),
        ] {
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(div().w(px(14.)).h(px(2.)).bg(self.line))
                    .child(div().size(px(10.)).rounded_full().bg(color))
                    .child(label),
            );
        }
        row
    }
}

impl Applied {
    pub(super) fn group_color(&self, id: usize, preview: Option<(usize, u32)>) -> Option<u32> {
        let j = self.selection.group_ids[id]?;
        Some(
            preview
                .filter(|(i, _)| *i == j)
                .map_or(self.groups[j].color, |(_, color)| color),
        )
    }
}

impl Graph {
    pub(super) fn highlight_center(&self) -> Option<usize> {
        self.moving_node()
            .or(self.pending)
            .map(|(i, _)| i)
            .or(self.focused)
            .or(self.hover)
    }
}

pub(super) fn neighbors(
    data: &Layout,
    center: Option<usize>,
    mode: vault::GraphHighlight,
) -> Vec<bool> {
    let mut highlighted = vec![false; data.nodes.len()];
    if let Some(focus) = center.filter(|&i| i < data.nodes.len()) {
        highlighted[focus] = true;
        for &(a, z, _) in &data.edges {
            if mode.includes(center, a, z) {
                highlighted[a] = true;
                highlighted[z] = true;
            }
        }
    }
    highlighted
}

#[cfg(test)]
mod tests {
    use super::*;
    use vault::GraphHighlight::{Both, Incoming, Outgoing};

    #[test]
    fn directed_emphasis_keeps_the_center_and_reciprocal_neighbor() {
        let data = Layout {
            nodes: (0..5)
                .map(|id| vault::graph::Vertex {
                    id,
                    pinned: false,
                    x: 0.,
                    y: 0.,
                    degree: 0,
                    incoming: 0,
                    hops: None,
                })
                .collect(),
            edges: vec![(1, 0, 3), (0, 2, 1), (3, 0, 1), (0, 3, 1), (1, 2, 1)],
            ..Default::default()
        };
        assert_eq!(
            neighbors(&data, Some(0), Incoming),
            [true, true, false, true, false]
        );
        assert_eq!(
            neighbors(&data, Some(0), Outgoing),
            [true, false, true, true, false]
        );
        assert_eq!(
            neighbors(&data, Some(0), Both),
            [true, true, true, true, false]
        );
        assert_eq!(
            neighbors(&data, Some(4), Incoming),
            [false, false, false, false, true]
        );
        assert_eq!(neighbors(&data, None, Both), [false; 5]);
    }
}
