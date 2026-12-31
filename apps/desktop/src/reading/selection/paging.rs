use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ScrollStep {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

fn distance(scroll: &Viewport) -> Result<Pixels, &'static str> {
    let height = scroll.bounds().size.height;
    if height <= px(0.) {
        return Err("Wait for the reading viewport");
    }
    Ok((height - px(32.)).max(px(32.)).min(height))
}

impl ScrollStep {
    pub(super) fn parse(key: &str) -> Option<Self> {
        Some(match key {
            "home" => Self::Home,
            "end" => Self::End,
            "up" => Self::Up,
            "down" => Self::Down,
            "pageUp" => Self::PageUp,
            "pageDown" => Self::PageDown,
            _ => return None,
        })
    }

    pub(super) fn key(e: &KeyDownEvent) -> Option<Self> {
        let m = e.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return None;
        }
        match e.keystroke.key.as_str() {
            "pageup" => Some(Self::PageUp),
            "pagedown" => Some(Self::PageDown),
            "space" => Some(if m.shift {
                Self::PageUp
            } else {
                Self::PageDown
            }),
            key if !m.shift => Self::parse(key),
            _ => None,
        }
    }

    pub(super) fn describe(scroll: &Viewport, layouts: &Layouts) -> serde_json::Value {
        serde_json::json!({"y":-f32::from(scroll.offset().y),
        "maxY":f32::from(scroll.max_offset().y),
        "height":f32::from(scroll.bounds().size.height),"position":scroll.reading_position(layouts),
        "sourceTop":scroll.sync_anchor().and_then(|(byte, fraction)| {
            let text = scroll.painted_source()?;
            Some(serde_json::json!({"byte":byte,"fraction":fraction,
                "line":text.byte_to_line_idx(byte, ropey::LineType::LF)+1}))
        })})
    }

    pub(super) fn apply(self, scroll: &Viewport) -> Result<(), &'static str> {
        let page = distance(scroll)?;
        let mut offset = scroll.offset();
        let min = -scroll.max_offset().y;
        offset.y = match self {
            Self::Home => px(0.),
            Self::End => min,
            Self::Up => offset.y + px(32.),
            Self::Down => offset.y - px(32.),
            Self::PageUp => offset.y + page,
            Self::PageDown => offset.y - page,
        }
        .clamp(min, px(0.));
        scroll.set_offset(offset);
        Ok(())
    }
}

impl Selection {
    pub(super) fn extend_page(
        &mut self,
        down: bool,
        page: &Arc<Page>,
        rows: &[vault::ReadingLine],
        hidden: &[bool],
        scroll: &Viewport,
    ) -> Result<(), &'static str> {
        if self.dragging || !self.page.ptr_eq(&Arc::downgrade(page)) {
            return Err("Select a position first");
        }
        let mut remaining = distance(scroll)?;
        // Measure wrapped lines in the current frame. An unmeasured row
        // still advances the selection by one logical line.
        let mut consume = |a: Option<Pixels>, b: Option<Pixels>| {
            let step = a.zip(b).map_or(px(32.), |(a, b)| (b - a).abs().max(px(1.)));
            remaining -= step;
            remaining <= px(0.)
        };
        if let Some(rect) = self.rectangle(page) {
            let (mut row, column) = rect.head;
            let mut y = self.page_y(rect.head, true);
            while let Some(next) = if down {
                row.checked_add(1)
            } else {
                row.checked_sub(1)
            } {
                if !rows.get(next).is_some_and(|line| {
                    !hidden[next]
                        && line
                            .table
                            .as_ref()
                            .is_some_and(|t| rect.same(t) && column < t.cells.len())
                }) {
                    break;
                }
                row = next;
                let next_y = self.page_y((row, column), true);
                if consume(y, next_y) {
                    break;
                }
                y = next_y;
            }
            self.select_cells(page, rows, hidden, rect.anchor, (row, column))?;
        } else {
            let mut y = self.page_y(self.head, false);
            let dir = if down { Direction::Down } else { Direction::Up };
            loop {
                let prior = (self.head, self.trailing);
                self.extend(dir, page, rows, hidden)?;
                if prior == (self.head, self.trailing) {
                    break;
                }
                let next_y = self.page_y(self.head, false);
                if consume(y, next_y) {
                    break;
                }
                y = next_y;
            }
        }
        self.reveal_head(scroll);
        Ok(())
    }
}
