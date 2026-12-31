//! One layout for menu availability, MCP snapshots and rendering. Only already
//! resolved, visible picture spans can become images in the clipboard.
use super::*;

pub(super) enum Part<'a> {
    Text {
        y: u32,
        line: String,
        bold: bool,
    },
    Picture {
        path: &'a str,
        origin: [u32; 2],
        size: [u32; 2],
        fill: bool,
    },
}

impl<'a> Part<'a> {
    fn whole(node: &Node, path: &'a str) -> Self {
        Self::Picture {
            path,
            origin: [0, 0],
            size: [node.width, node.height],
            fill: false,
        }
    }
}

struct Flow<'a> {
    parts: Vec<Part<'a>>,
    width: u32,
    bottom: u32,
    y: u32,
    rows: usize,
}

impl<'a> Flow<'a> {
    fn text(&mut self, text: &str, bold: bool) {
        if text.is_empty() || self.rows == 0 {
            return;
        }
        let room = (self.bottom.saturating_sub(self.y) / 23) as usize;
        let cols = (self.width / 9).clamp(1, 180) as usize;
        for line in lines(text, cols, room.min(self.rows)) {
            self.parts.push(Part::Text {
                y: self.y + 17,
                line,
                bold,
            });
            self.y += 23;
            self.rows -= 1;
        }
    }

    fn picture(&mut self, pic: &'a vault::Picture, cache: &pictures::Cache) {
        let room = self.bottom.saturating_sub(self.y);
        if room == 0 || self.rows == 0 {
            return;
        }
        let natural = cache
            .board_image(&pic.path)
            .map(|(_, wh)| wh)
            .unwrap_or([1, 1]);
        let (width, height) = pic.size.unwrap_or((natural[0], None));
        let size = fit(natural, width, height, [self.width, room]);
        self.parts.push(Part::Picture {
            path: &pic.path,
            origin: [14, self.y],
            size,
            fill: height.is_some(),
        });
        self.y += size[1] + 4;
        self.rows -= 1;
    }
}

fn fit(natural: [u32; 2], width: u32, height: Option<u32>, space: [u32; 2]) -> [u32; 2] {
    let w = width.max(1) as f64;
    let h = height.map_or_else(
        || w * natural[1].max(1) as f64 / natural[0].max(1) as f64,
        |h| h.max(1) as f64,
    );
    let scale = (space[0] as f64 / w).min(space[1] as f64 / h).min(1.);
    [w, h].map(|v| (v * scale).round().max(1.) as u32)
}

pub(super) fn layout<'a>(v: &'a View, node: &'a Node, cache: &pictures::Cache) -> Vec<Part<'a>> {
    if let Some(path) = node.image_path() {
        return vec![Part::whole(node, path)];
    }
    let Some(card) = v.previews.get(&node.id) else {
        return Vec::new();
    };
    if let Some(pic) = &card.picture {
        if let Some((width, height)) = pic.size {
            let natural = cache
                .board_image(&pic.path)
                .map(|(_, wh)| wh)
                .unwrap_or([1, 1]);
            let size = fit(natural, width, height, [node.width, node.height]);
            let origin = [
                node.width.saturating_sub(size[0]) / 2,
                node.height.saturating_sub(size[1]) / 2,
            ];
            return vec![Part::Picture {
                path: &pic.path,
                origin,
                size,
                fill: false,
            }];
        }
        return vec![Part::whole(node, &pic.path)];
    }
    if node.width <= 28
        || node.height <= 28
        || !card
            .spans
            .iter()
            .any(|(_, a)| matches!(a, vault::Inline::Picture(_)))
    {
        return Vec::new();
    }
    let mut flow = Flow {
        parts: Vec::new(),
        width: node.width - 28,
        bottom: node.height - 14,
        y: 14,
        rows: 100,
    };
    let mut pics = card.visible_picture_spans().peekable();
    for (_, block) in card.visible_blocks() {
        if flow.y >= flow.bottom || flow.rows == 0 {
            break;
        }
        let start = block.text.start;
        let end = start + block.displayed(&card.text).len();
        let bold = matches!(block.style, vault::board::CardStyle::Heading(_));
        let mut cursor = start;
        while pics.next_if(|(range, _)| range.start < start).is_some() {}
        while let Some((range, pic)) = pics.next_if(|(range, _)| range.start < end) {
            if range.start < cursor || range.end > end {
                continue;
            }
            flow.text(&card.text[cursor..range.start], bold);
            flow.picture(pic, cache);
            cursor = range.end;
        }
        flow.text(&card.text[cursor..end], bold);
    }
    flow.parts
}
