//! Semantic markup for projected cell text. No raw HTML, URLs, image data
//! or original source offsets are emitted into the clipboard.
use crate::markup::{Format, Output};

fn tags(style: Format) -> (&'static str, &'static str) {
    match style {
        Format::Strong => ("<strong>", "</strong>"),
        Format::Emphasis => ("<em>", "</em>"),
        Format::Strike => ("<del>", "</del>"),
        Format::Highlight => ("<mark>", "</mark>"),
        Format::Code => ("<code>", "</code>"),
    }
}

fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' => out.push_str("<br>"),
            '\t' => out.push_str("&#9;"),
            _ => out.push(c),
        }
    }
}

pub(super) fn write_inline(out: &mut String, cell: &Output) {
    if cell.formats.is_empty() {
        escape(out, &cell.text);
        return;
    }
    // A caption or highlight can cross another style. Process all boundaries
    // at a byte offset together, merging adjacent runs of the same style.
    let mut edges = Vec::with_capacity(cell.formats.len() * 2);
    for (span, style) in &cell.formats {
        if span.is_empty() || cell.text.get(span.clone()).is_none() {
            continue;
        }
        edges.push((span.start, *style, true));
        edges.push((span.end, *style, false));
    }
    edges.sort_by_key(|e| e.0);
    let mut depth = [0usize; 5];
    let mut stack = Vec::<Format>::new();
    let mut offset = 0;
    for group in edges.chunk_by(|a, b| a.0 == b.0) {
        let at = group[0].0;
        escape(out, &cell.text[offset..at]);
        offset = at;
        for &(_, style, start) in group {
            let count = &mut depth[style as usize];
            if start {
                *count += 1;
            } else {
                *count -= 1;
            }
        }
        // Close only as far as the outermost expired tag. Reopen any
        // still-active inner styles so the resulting HTML is well nested.
        if let Some(first) = stack.iter().position(|&s| depth[s as usize] == 0) {
            for &style in stack[first..].iter().rev() {
                out.push_str(tags(style).1);
            }
            stack.retain(|&s| depth[s as usize] != 0);
            for &style in &stack[first..] {
                out.push_str(tags(style).0);
            }
        }
        for &(_, style, start) in group {
            if start && !stack.contains(&style) {
                out.push_str(tags(style).0);
                stack.push(style);
            }
        }
    }
    escape(out, &cell.text[offset..]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use Format::*;

    #[test]
    fn crossing_runs_and_duplicate_edges_keep_tags_balanced() {
        let cell = Output {
            text: "Жbcde".into(),
            formats: vec![
                (0..3, Strong),
                (2..4, Emphasis),
                (3..5, Strong),
                (4..6, Highlight),
                (4..5, Strong),
            ],
            ..Default::default()
        };
        let mut html = String::new();
        write_inline(&mut html, &cell);
        assert_eq!(
            html,
            "<strong>Ж<em>bc</em><mark>d</mark></strong><mark>e</mark>"
        );
    }

    #[test]
    fn cell_html_keeps_style_but_not_link_targets() {
        let src = "| x |\n| --- |\n| [**Я**](https://example.org) *да* ~~нет~~ ==цвет== `<b>` |";
        let data = crate::copy_table_html(src, 2..2, crate::TableCopy::Table).unwrap();
        for part in [
            "<strong>Я</strong>",
            "<em>да</em>",
            "<del>нет</del>",
            "<mark>цвет</mark>",
            "<code>&lt;b&gt;</code>",
        ] {
            assert!(data.html.contains(part), "{}", data.html);
        }
        assert!(!data.html.contains("example.org"));
        assert!(!data.html.contains("<a "));
        assert_eq!(data.tsv, "x\nЯ да нет цвет <b>");
    }
}
