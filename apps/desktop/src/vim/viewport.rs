//! Navigation in laid-out text. Never target overscan, media spacers or hidden YAML.
use super::*;

struct Viewport {
    top: f64,
    height: f64,
    line: f64,
}

impl Viewport {
    fn read(s: &Source) -> Option<Self> {
        let map = s.0.display_map();
        if !ropes_are_instances(map.text(), s.rope()) && map.text() != s.rope() {
            return None;
        }
        let (top, height, line) = s.0.display_viewport_f64()?;
        Some(Self { top, height, line })
    }

    fn rows(&self, s: &Source) -> Option<Vec<usize>> {
        let map = s.0.display_map();
        let start =
            s.0.display_row_at_y_f64(self.top)?
                .max(map.offset_to_display_row(s.first(), false));
        let bottom = self.top + self.height;
        let last = s.0.display_row_at_y_f64(bottom)?;
        let mut rows = Vec::new();
        let mut partial = Vec::new();
        for row in start..=last {
            if map.is_spacer_row(row) {
                continue;
            }
            let y = s.0.display_row_top_f64(row)?;
            let height = s.0.display_row_height_f64(row)?;
            if y >= bottom || y + height <= self.top {
                continue;
            }
            if y + 0.01 >= self.top && y + height <= bottom + 0.01 {
                rows.push(row);
            } else {
                partial.push(row);
            }
        }
        Some(if rows.is_empty() { partial } else { rows })
    }

    fn scroll(&self, s: &Source, top: f64) -> f64 {
        -top.clamp(0., (s.0.content_height_f64() - self.height).max(0.))
    }
}

impl State {
    pub(super) fn window_motion(
        &mut self,
        s: &Source,
        key: char,
        n: usize,
        op: Option<char>,
    ) -> Option<Action> {
        let view = Viewport::read(s)?;
        let rows = view.rows(s)?;
        let row = match key {
            'H' => *rows.get((n - 1).min(rows.len().saturating_sub(1)))?,
            'L' => *rows.get(rows.len().saturating_sub(n))?,
            'M' => {
                let center = view.top + view.height / 2.;
                *rows.iter().min_by_key(|&&row| {
                    let top = s.0.display_row_top_f64(row).unwrap_or_default();
                    let height = s.0.display_row_height_f64(row).unwrap_or(view.line);
                    ((top + height / 2. - center).abs() * 100.).round() as u64
                })?
            }
            _ => return None,
        };
        let range = s.display_range(row)?;
        let start = range.start;
        let text = s.rope().slice(range).to_string();
        let target = start
            + text
                .grapheme_indices(true)
                .find(|(_, g)| !g.chars().all(char::is_whitespace))
                .map_or(0, |(i, _)| i);
        Some(if let Some(op) = op {
            self.operate(s, op, s.lines(s.0.cursor().max(s.first()), target), true)
        } else if let Some((a, _, lines)) = self.visual {
            self.select(s, a, target, lines)
        } else {
            cursor(target)
        })
    }

    pub(super) fn align_view(&mut self, s: &Source, key: char, count: usize) -> Option<Action> {
        let view = Viewport::read(s)?;
        let head = self
            .visual
            .map_or(s.0.cursor().max(s.first()), |(_, h, _)| h);
        let target = if count == 0 {
            head
        } else {
            let line = (s.row(s.first()) + count - 1).min(s.row(s.last()));
            s.indent(line)
        };
        let at = if matches!(key, '.' | '-' | '\r') {
            s.indent(s.row(target))
        } else {
            target
        };
        let map = s.0.display_map();
        let row = map.offset_to_display_row(at, false);
        let visible = s.display_range(row)?;
        if at < visible.start || at > visible.end {
            return None;
        }
        let y = s.0.display_row_top_f64(row)?;
        let margin = (view.height - s.0.display_row_height_f64(row)?).max(0.);
        let top = match key {
            't' | '\r' => y,
            'z' | '.' => y - margin / 2.,
            'b' | '-' => y - margin,
            _ => return None,
        };
        let action = if let Some((a, _, lines)) = self.visual {
            self.select(s, a, at, lines)
        } else {
            cursor(at)
        };
        let Action::Select(range, backward) = action else {
            return None;
        };
        Some(Action::Viewport(range, backward, view.scroll(s, top)))
    }

    pub(super) fn page_move(&mut self, s: &Source, key: char, count: usize) -> Option<Action> {
        let view = Viewport::read(s)?;
        let head = self
            .visual
            .map_or(s.0.cursor().max(s.first()), |(_, h, _)| h);
        let map = s.0.display_map();
        let before =
            s.0.display_row_top_f64(map.offset_to_display_row(head, false))?;
        let down = matches!(key, '\x04' | '\x06');
        let full = matches!(key, '\x06' | '\x02');
        let n = if full {
            let page = view.rows(s)?.len();
            page.saturating_sub(2)
                .max(1)
                .saturating_mul(count.max(1))
                .min(map.display_row_count())
        } else if count > 0 {
            count
        } else {
            match self.half_page {
                Some(remembered) => remembered,
                None => (view.rows(s)?.len() / 2).max(1),
            }
        };
        let Action::Select(range, backward) =
            self.screen_move(s, if down { 'j' } else { 'k' }, n, None)?
        else {
            return None;
        };
        let target = self.visual.map_or(range.start, |(_, h, _)| h);
        let target_row = map.offset_to_display_row(target, false);
        let after = s.0.display_row_top_f64(target_row)?;
        let target_height = s.0.display_row_height_f64(target_row)?;
        if !full && count > 0 {
            self.half_page = Some(count);
        }
        let relative = (before - view.top).clamp(0., (view.height - target_height).max(0.));
        Some(Action::Viewport(
            range,
            backward,
            view.scroll(s, after - relative),
        ))
    }
}
