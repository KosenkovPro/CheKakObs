//! Measured keyboard navigation shared by command palettes, quick switchers and MCP.
use gpui::{ScrollHandle, px};
use serde_json::{Value, json};

pub(crate) struct PickerViewport<'a> {
    scroll: &'a ScrollHandle,
    count: usize,
    selected: usize,
    measured: bool,
}

impl<'a> PickerViewport<'a> {
    pub fn new(scroll: &'a ScrollHandle, count: usize, selected: usize) -> Self {
        let bounds = scroll.bounds();
        let measured = count > 0
            && bounds.size.height > px(0.)
            && bounds.size.width > px(0.)
            && scroll.bounds_for_item(count - 1).is_some()
            && scroll.bounds_for_item(count).is_none();
        Self {
            scroll,
            count,
            selected: selected.min(count.saturating_sub(1)),
            measured,
        }
    }

    pub fn page(&self, down: bool) -> usize {
        let last = self.count.saturating_sub(1);
        let step = |i: usize| {
            if down {
                i.saturating_add(1).min(last)
            } else {
                i.saturating_sub(1)
            }
        };
        let mut i = self.selected;
        if !self.measured {
            // The first key can arrive before GPUI has laid out a new query.
            return step(i);
        }
        let Some(origin) = self.scroll.bounds_for_item(i) else {
            return step(i);
        };
        let height = self.scroll.bounds().size.height;
        while step(i) != i {
            let Some(row) = self.scroll.bounds_for_item(step(i)) else {
                break;
            };
            let distance = if down {
                row.top() - origin.top()
            } else {
                origin.bottom() - row.bottom()
            };
            if distance > height {
                break;
            }
            i = step(i);
        }
        if i == self.selected { step(i) } else { i }
    }

    pub fn select(&self, args: &Value, relative: bool) -> Result<usize, &'static str> {
        let index = args["index"].as_u64().ok_or("Missing index")? as usize;
        if index >= self.count {
            return Err("Unknown picker row");
        }
        let Some(direction) = args.get("direction") else {
            return Ok(index);
        };
        if !relative || index != self.selected {
            return Err("Use the selected row index from desktop_picker");
        }
        self.destination(direction.as_str().unwrap_or_default())
    }

    pub fn destination(&self, direction: &str) -> Result<usize, &'static str> {
        if self.count == 0 {
            return Err("No picker rows");
        }
        match direction {
            "pageUp" => Ok(self.page(false)),
            "pageDown" => Ok(self.page(true)),
            "up" | "moveUp" => Ok((self.selected + self.count - 1) % self.count),
            "down" | "moveDown" => Ok((self.selected + 1) % self.count),
            "first" => Ok(0),
            "last" => Ok(self.count - 1),
            _ => Err("Invalid picker direction"),
        }
    }

    pub fn scroll_to(&self, value: &Value) -> Result<f32, &'static str> {
        let y = value
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.)
            .ok_or("Supply a nonnegative scrollY")?;
        if !self.measured {
            return Err("Wait for picker layout");
        }
        let y = (y as f32).min(f32::from(self.scroll.max_offset().y).max(0.));
        self.scroll
            .set_offset(gpui::point(self.scroll.offset().x, -px(y)));
        Ok(y)
    }

    pub fn describe(&self) -> Value {
        let bounds = self.scroll.bounds();
        let offset = self.scroll.offset().y;
        let mut first = None;
        let mut last = None;
        let mut clipped = [0f32; 2];
        if self.measured {
            for i in self.scroll.top_item()..self.count {
                let Some(row) = self.scroll.bounds_for_item(i) else {
                    break;
                };
                let top = row.top() + offset;
                let bottom = row.bottom() + offset;
                if top >= bounds.bottom() {
                    break;
                }
                if bottom <= bounds.top() {
                    continue;
                }
                if first.is_none() {
                    first = Some(i);
                    clipped[0] = f32::from(bounds.top() - top).max(0.);
                }
                clipped[1] = f32::from(bottom - bounds.bottom()).max(0.);
                last = Some(i);
            }
        }
        json!({
            "rowCount":self.count,"selectedRow":(self.count>0).then_some(self.selected),
            "measured": self.measured, "first":first, "last":last,
            "clippedTop":clipped[0], "clippedBottom":clipped[1],
            "height":self.measured.then(||f32::from(bounds.size.height)),
            "scrollY":self.measured.then(||f32::from(-offset)),
            "maxScrollY":self.measured.then(||f32::from(self.scroll.max_offset().y)),
            "pageUp":(self.count>0).then(||self.page(false)),
            "pageDown":(self.count>0).then(||self.page(true))
        })
    }
}

pub(crate) fn palette_position(d: &crate::Desk, index: usize, total: usize) -> gpui::Div {
    use gpui::prelude::*;
    let position = (index.saturating_add(1)).min(total);
    gpui::div()
        .flex_none()
        .text_xs()
        .text_color(d.muted_text())
        .child(format!("{position} / {total}"))
}

pub(crate) fn palette_hint(cmd: &crate::Cmd, label: &str, lang: vault::UiLanguage) -> String {
    if let crate::Cmd::Extension(package, command) = cmd {
        format!(
            "{label}\n{}\n{}",
            crate::extensions::command_id(package, command),
            command.action.describe_for(lang)
        )
    } else {
        label.to_owned()
    }
}
