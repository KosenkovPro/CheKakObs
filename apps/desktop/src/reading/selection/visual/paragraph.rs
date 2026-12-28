use super::*;

struct Part {
    bytes: Range<usize>,
    bounds: Bounds<Pixels>,
    text: Option<(Run, usize)>,
    line: usize,
}

#[derive(Default)]
pub(super) struct Paragraph {
    pub(super) column: Option<usize>,
    parts: Vec<Part>,
}
impl Paragraph {
    pub(super) fn text(&mut self, run: Run, layout: &TextLayout) {
        let height = layout.line_height();
        let origin = layout.bounds().origin;
        // Layout may be prepainted again within the same frame.
        if self.parts.last().is_some_and(|p| p.bytes.end > run.offset) {
            self.parts.retain(|p| {
                p.text
                    .as_ref()
                    .is_none_or(|(old, _)| old.offset != run.offset)
            });
        }
        let first = self.parts.len();
        for n in 0..=run.last() {
            let bytes = run.offset + run.start(n)..run.offset + run.start(n + 1);
            let width = (run.start_x(n + 1) - run.start_x(n)).max(px(0.));
            self.parts.push(Part {
                bytes,
                bounds: Bounds::new(point(origin.x, origin.y + height * n), size(width, height)),
                text: Some((
                    Run {
                        offset: run.offset,
                        shaped: run.shaped.clone(),
                    },
                    n,
                )),
                line: first + n,
            });
        }
    }
    pub(super) fn clear_objects(&mut self) {
        self.parts.retain(|p| p.text.is_some());
    }
    pub(super) fn widget(&mut self, bytes: Range<usize>, bounds: Bounds<Pixels>) {
        self.parts.push(Part {
            bytes,
            bounds,
            text: None,
            line: 0,
        })
    }
    pub(super) fn arrange(&mut self) {
        // Flex children are centered on their row. A tall image must not
        // collapse the wrapped lines of the adjacent text into one line.
        self.parts.sort_by_key(|p| p.bytes.start);
        let mut line = 0;
        for i in 1..self.parts.len() {
            let a = &self.parts[i - 1];
            let b = &self.parts[i];
            let dy = (a.bounds.center().y - b.bounds.center().y).abs();
            if b.bounds.left() < a.bounds.right() - px(0.5)
                || dy >= a.bounds.size.height.min(b.bounds.size.height) * 0.75
            {
                line += 1;
            }
            self.parts[i].line = line;
        }
    }
    pub(super) fn contiguous(&self) -> bool {
        self.parts
            .windows(2)
            .all(|pair| pair[0].bytes.end == pair[1].bytes.start)
    }
    fn pieces(&self, line: usize) -> &[Part] {
        let from = self.parts.partition_point(|p| p.line < line);
        let end = self.parts.partition_point(|p| p.line <= line);
        &self.parts[from..end]
    }
    pub(super) fn last(&self) -> usize {
        self.parts.last().unwrap().line
    }
    pub(super) fn line(&self, byte: usize, trailing: bool) -> usize {
        let at = self
            .parts
            .partition_point(|p| p.bytes.end < byte || (!trailing && p.bytes.end == byte));
        self.parts[at.min(self.parts.len() - 1)].line
    }
    pub(super) fn start(&self, n: usize) -> usize {
        self.pieces(n)[0].bytes.start
    }
    pub(super) fn end(&self, n: usize) -> usize {
        self.pieces(n).last().unwrap().bytes.end
    }
    pub(super) fn top(&self, n: usize) -> Pixels {
        self.pieces(n).iter().map(|p| p.bounds.top()).min().unwrap()
    }
    pub(super) fn height(&self, n: usize) -> Pixels {
        self.pieces(n)
            .iter()
            .map(|p| p.bounds.bottom())
            .max()
            .unwrap()
            - self.top(n)
    }
    pub(super) fn width(&self, n: usize) -> Pixels {
        let pieces = self.pieces(n);
        pieces.last().unwrap().bounds.right() - pieces[0].bounds.left()
    }
    pub(super) fn objects(&self, n: usize) -> Vec<[usize; 2]> {
        self.pieces(n)
            .iter()
            .filter(|p| p.text.is_none() && !p.bytes.is_empty())
            .map(|p| [p.bytes.start, p.bytes.end])
            .collect()
    }
    pub(super) fn snap_inside_object(&self, at: usize, forward: bool) -> usize {
        let index = self.parts.partition_point(|p| p.bytes.end <= at);
        match self.parts.get(index) {
            Some(part) if part.text.is_none() && part.bytes.start < at => {
                if forward {
                    part.bytes.end
                } else {
                    part.bytes.start
                }
            }
            _ => at,
        }
    }

    pub(super) fn object_edge(&self, at: usize, right: bool) -> Option<usize> {
        let index = self
            .parts
            .partition_point(|p| p.bytes.end < at || (right && p.bytes.end == at));
        let p = self.parts.get(index)?;
        if p.text.is_some() {
            return None;
        }
        if right && p.bytes.contains(&at) {
            Some(p.bytes.end)
        } else if !right && p.bytes.start < at && at <= p.bytes.end {
            Some(p.bytes.start)
        } else {
            None
        }
    }
    pub(super) fn x(&self, n: usize, byte: usize) -> Pixels {
        let pieces = self.pieces(n);
        let p = pieces
            .iter()
            .find(|p| p.bytes.end >= byte)
            .unwrap_or(pieces.last().unwrap());
        let local = match &p.text {
            Some((run, k)) => run.x(*k, byte.clamp(p.bytes.start, p.bytes.end)),
            None if !p.bytes.is_empty() && byte >= p.bytes.end => p.bounds.size.width,
            None => px(0.),
        };
        p.bounds.left() - pieces[0].bounds.left() + local
    }
    pub(super) fn nearest(&self, n: usize, x: Pixels, text: &str) -> Option<(usize, bool)> {
        let pieces = self.pieces(n);
        let abs = pieces[0].bounds.left() + x;
        let p = pieces.iter().min_by_key(|p| {
            (p.bounds.left() - abs)
                .max(abs - p.bounds.right())
                .max(px(0.))
        })?;
        let at = match &p.text {
            Some((run, k)) => run.nearest(*k, abs - p.bounds.left(), text)?.0,
            None if abs < p.bounds.center().x => p.bytes.start,
            None => p.bytes.end,
        };
        Some((at, at == self.end(n)))
    }
}
