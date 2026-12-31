use super::*;
use gpui_component::input::{RangeDecoration, RangeDecorationCollection, RangeDecorationStyle};
use serde_json::{Value, json};

const MAX_QUERY: usize = 512;
const MAX_ROWS: usize = 512;
const MAX_BYTES: usize = 128 * 1024;
const MAX_HITS: usize = 256;

#[derive(Default)]
struct Matches {
    active: bool,
    truncated: bool,
    hits: Vec<Range<usize>>,
}

fn selection(field: &EditorState) -> Option<Range<usize>> {
    let range = field.selected_range();
    if range.is_empty()
        || range.len() > MAX_QUERY
        || field.is_composing()
        || field.search_session().is_active()
        || field.context_menu_capabilities().is_masked()
        || field.selection_summary().0 != 1
    {
        return None;
    }
    Some(range)
}

// Search each laid-out source line independently. Splitting around the
// selection keeps a partially overlapping match from hiding the next one.
fn collect(text: &Rope, selected: Range<usize>, rows: &[usize]) -> Matches {
    let mut result = Matches::default();
    let needle = text.slice(selected.clone()).to_string();
    if needle.trim().is_empty() || needle.contains(['\r', '\n']) {
        return result;
    }
    result.active = true;
    result.truncated = rows.len() > MAX_ROWS;
    let last = text.byte_to_line_idx(text.len(), LineType::LF);
    let mut budget = MAX_BYTES;
    for &row in rows.iter().take(MAX_ROWS) {
        if row > last {
            result.truncated = true;
            break;
        }
        let start = text.line_to_byte_idx(row, LineType::LF);
        let end = if row == last {
            text.len()
        } else {
            text.line_to_byte_idx(row + 1, LineType::LF)
        };
        if end - start > budget {
            result.truncated = true;
            continue;
        }
        budget -= end - start;
        if end - start < needle.len() {
            continue;
        }
        let line = text.slice(start..end).to_string();
        let left = selected.start.clamp(start, end) - start;
        let right = selected.end.clamp(start, end) - start;
        let offsets = line[..left]
            .rmatch_indices(needle.as_str())
            .map(|(i, _)| i)
            .chain(
                line[right..]
                    .match_indices(needle.as_str())
                    .map(|(i, _)| right + i),
            );
        for offset in offsets {
            if result.hits.len() == MAX_HITS {
                result.truncated = true;
                break;
            }
            result
                .hits
                .push(start + offset..start + offset + needle.len());
        }
        if result.hits.len() == MAX_HITS && rows.last() != Some(&row) {
            result.truncated = true;
            break;
        }
    }
    result.hits.sort_unstable_by_key(|r| r.start);
    result
}

pub(crate) fn snapshot(field: &EditorState) -> Value {
    let text = field.text();
    let rows = field.laid_out_buffer_lines();
    let report = selection(field)
        .map(|range| collect(text, range, rows))
        .unwrap_or_default();
    let ranges = report
        .hits
        .iter()
        .map(|r| {
            json!({
                "start":text.byte_to_char_idx(r.start), "end":text.byte_to_char_idx(r.end)
            })
        })
        .collect::<Vec<_>>();
    json!({"active": report.active, "layoutReady": !rows.is_empty(),
        "truncated":report.truncated, "ranges":ranges})
}

struct Last {
    text: Rope,
    selected: Range<usize>,
    rows: Vec<usize>,
    light: bool,
    version: u64,
}

pub(super) struct MatchLayer {
    layer: RangeDecorationCollection,
    last: Option<Last>,
}

impl MatchLayer {
    pub(super) fn new(editor: &Entity<EditorState>, cx: &mut App) -> Self {
        Self {
            layer: editor.update(cx, |field, cx| {
                field.create_range_decorations_collection(vec![], cx)
            }),
            last: None,
        }
    }

    pub(super) fn clear(&mut self, cx: &mut App) {
        if self.last.take().is_some() {
            self.layer.clear(cx);
        }
    }

    pub(super) fn refresh(&mut self, editor: &Entity<EditorState>, light: bool, cx: &mut App) {
        let field = editor.read(cx);
        let Some(selected) = selection(field) else {
            self.clear(cx);
            return;
        };
        let text = field.text();
        let rows = field.laid_out_buffer_lines();
        let visible = &rows[..rows.len().min(MAX_ROWS)];
        let version = colors::version();
        if self.last.as_ref().is_some_and(|last| {
            last.selected == selected
                && last.rows == visible
                && last.version == version
                && last.light == light
                && ropes_are_instances(&last.text, text)
        }) {
            return;
        }
        let report = collect(text, selected.clone(), rows);
        self.last = Some(Last {
            text: text.clone(),
            selected,
            rows: visible.to_vec(),
            light,
            version,
        });
        let accent = colors::color(
            light,
            "--text-accent",
            rgb(if light { 0x6541ad } else { 0xb59af5 }),
        );
        let fill = Rgba {
            a: if light { 0.14 } else { 0.20 },
            ..accent
        };
        self.layer.set(
            report
                .hits
                .into_iter()
                .map(|range| {
                    RangeDecoration::new(range)
                        .with_style(RangeDecorationStyle::Fill)
                        .with_color(fill.into())
                })
                .collect(),
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_occurrences_skip_hidden_lines_and_keep_scalar_boundaries() {
        let src = "ёж Ёж ёж\nёж\n😀 ёж";
        let t = Rope::from(src);
        let width = "ёж".len();
        let m = collect(&t, 0..width, &[0, 2]);
        let first = src.find("ёж\n").unwrap();
        let last = src.rfind("ёж").unwrap();
        assert!(m.active && !m.truncated);
        assert_eq!(m.hits, [first..first + width, last..last + width]);
        assert!(!collect(&t, width..width + 1, &[0]).active);
        assert!(!collect(&t, 0..first + width + 1, &[0]).active);
        assert_eq!(
            collect(&Rope::from("aaaaa"), 1..3, &[0]).hits.as_slice(),
            std::slice::from_ref(&(3..5))
        );
        let capped = collect(&Rope::from("x".repeat(MAX_HITS + 2)), 0..1, &[0]);
        assert!(capped.truncated);
        assert_eq!(capped.hits.len(), MAX_HITS);
    }
}
