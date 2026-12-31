use super::*;
use serde_json::{Value, json};
use vault::bases::Table;

pub(super) type TableFont = std::rc::Rc<std::cell::RefCell<Option<(gpui::TextStyle, Pixels)>>>;

impl View {
    pub(super) fn fit_pixels(&self, column: usize, w: &Window) -> Result<u16, &'static str> {
        let table = self.header_table().ok_or("Show a table first")?;
        let title = table.headers.get(column).ok_or("Unknown column")?;
        let font = self.table_font.borrow();
        let (style, rem) = font.as_ref().ok_or("Wait for table layout")?;
        let size = style.font_size.to_pixels(*rem);
        let measure = |text: &str, bold: bool| {
            let text = text.lines().next().unwrap_or_default();
            if text.len() > 16384 {
                return px(4096.);
            }
            let mut run = style.to_run(text.len());
            if bold {
                run.font.weight = FontWeight::SEMIBOLD;
            }
            w.text_system()
                .shape_line(text.to_owned().into(), size, &[run], None)
                .width
        };
        let mut widest = measure(&self.column_title(table, column, title, " ↓"), true);
        for (i, row) in table.rows.iter().enumerate().skip(self.offset).take(PAGE) {
            if widest >= px(4096.) {
                break;
            }
            if !self.folds.hidden(table, i) {
                let value = self.column_format(table, column).text(row, column);
                widest = widest.max(measure(&value, false));
            }
        }
        // px_3 on both sides, the separator and rounding to whole pixels.
        Ok((f32::from(widest) + 1.5 * f32::from(*rem) + 2.)
            .ceil()
            .clamp(48., 4096.) as u16)
    }

    pub(super) fn displayed_widths(&self, table: &Table) -> Vec<f32> {
        let mut widths = table.widths.clone();
        if let Some(drag) = &self.resize
            && let Some(width) = widths.get_mut(drag.column)
        {
            *width = f32::from(drag.current);
        }
        widths
    }

    pub(super) fn pinned_header(&self, headings: Div) -> Stateful<Div> {
        let scroll = self.scroll.clone();
        div()
            .id("base-pinned-header")
            .w_full()
            .min_w_0()
            .flex_none()
            .overflow_hidden()
            .child(headings.relative().left(scroll.offset().x))
            .on_scroll(move |event: &ScrollEvent, w, cx| {
                if event.modifiers.control || event.modifiers.platform || event.modifiers.alt {
                    return;
                }
                let delta = event.delta.pixel_delta(px(32.));
                let shift = event.modifiers.shift && delta.x == px(0.);
                let delta = if shift { point(delta.y, px(0.)) } else { delta };
                let old = scroll.offset();
                let max = scroll.max_offset();
                let next = point(
                    (old.x + delta.x).clamp(-max.x, px(0.)),
                    (old.y + delta.y).clamp(-max.y, px(0.)),
                );
                if next != old {
                    scroll.set_offset(next);
                    w.refresh();
                    cx.stop_propagation();
                }
            })
    }

    fn header_table(&self) -> Option<&Table> {
        let table = self.data.as_ref()?.as_ref().ok()?.table.as_ref().ok()?;
        (!self.source
            && self.edit.is_none()
            && self.summary.is_none()
            && self.paste.is_none()
            && !self.editing_cursor()
            && table.presentation == Presentation::Table)
            .then_some(table)
    }

    pub(super) fn header_state(&self) -> Value {
        let Some(table) = self.header_table() else {
            return Value::Null;
        };
        let viewport = f32::from(self.scroll.bounds().size.width);
        if viewport <= 0. {
            return Value::Null;
        }
        let mut left = f32::from(self.scroll.offset().x);
        let mut visible = Vec::new();
        for (index, width) in self.displayed_widths(table).into_iter().enumerate() {
            let right = left + width;
            if right > 0. && left < viewport {
                let (selected, full) = self.header_selection(index);
                visible.push(json!({"column":index,"left":left,"width":width,
                    "selected":selected,"wholeColumn":full,"cellFormat":self.column_format(table,index).id(),
                    "clippedLeft":left<0.,"clippedRight":right>viewport}));
            }
            left = right;
        }
        json!({"pinned":true,"viewportWidth":viewport,"visibleColumns":visible})
    }

    pub(super) fn reveal_column(&self, index: usize) -> Result<(), &'static str> {
        let table = self.header_table().ok_or("Show a table first")?;
        let widths = self.displayed_widths(table);
        let width = *widths.get(index).ok_or("Unknown column")?;
        let viewport = f32::from(self.scroll.bounds().size.width);
        if viewport <= 0. {
            return Err("Wait for the table to be laid out");
        }
        let left = widths[..index].iter().sum::<f32>();
        let old = self.scroll.offset();
        let start = -f32::from(old.x);
        let next = if left < start || width >= viewport {
            left
        } else if left + width > start + viewport {
            left + width - viewport
        } else {
            start
        };
        self.scroll
            .set_offset(point(-px(next).min(self.scroll.max_offset().x), old.y));
        Ok(())
    }
}
