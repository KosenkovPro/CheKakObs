//! Navigation-only headings must never become input to section moves.
use super::*;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

#[derive(Debug, PartialEq, Eq)]
pub struct NavigationHeading {
    heading: Heading,
    pub nested: bool,
}

impl std::ops::Deref for NavigationHeading {
    type Target = Heading;
    fn deref(&self) -> &Heading {
        &self.heading
    }
}

pub fn navigation_outline(text: &str) -> Vec<NavigationHeading> {
    with_roots(text, outline(text))
}

pub(super) fn with_roots(text: &str, roots: Vec<Heading>) -> Vec<NavigationHeading> {
    let mut result: Vec<_> = roots
        .into_iter()
        .map(|heading| NavigationHeading {
            heading,
            nested: false,
        })
        .collect();
    if !text.contains(['#', '=', '-']) || !text.contains(['>', '-', '+', '*', '.', ')']) {
        return result;
    }
    let (projected, _) = crate::delimiters::project(text);
    let body = properties::body(&projected);
    let offset = projected[..projected.len() - body.len()].lines().count();
    let starts: Vec<_> = std::iter::once(0)
        .chain(body.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let mut containers = Vec::new();
    let mut active: Vec<(usize, usize)> = Vec::new();
    let mut hidden = 0usize;
    let mut nested = Vec::<NavigationHeading>::new();
    let mut roots = result.iter().peekable();
    let mut base_depth = 0;
    let mut events = Parser::new_ext(
        body,
        Options::ENABLE_MATH | Options::ENABLE_FOOTNOTES | Options::ENABLE_TABLES,
    )
    .into_offset_iter();
    while let Some((event, span)) = events.next() {
        let level = match event {
            Event::Start(Tag::BlockQuote(_) | Tag::Item) => {
                containers.push(span);
                continue;
            }
            Event::End(TagEnd::BlockQuote(_) | TagEnd::Item) => {
                containers.pop();
                continue;
            }
            Event::Start(Tag::FootnoteDefinition(_)) => {
                hidden += 1;
                continue;
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                hidden -= 1;
                continue;
            }
            Event::Start(Tag::Heading { level, .. }) if !containers.is_empty() && hidden == 0 => {
                level as usize
            }
            _ => continue,
        };
        let row = offset + starts.partition_point(|&i| i <= span.start) - 1;
        while let Some(root) = roots.next_if(|h| h.row < row) {
            base_depth = root.depth + 1;
        }
        let container = containers.last().unwrap();
        let end = offset + starts.partition_point(|&i| i < container.end);
        let mut visible = String::new();
        for (event, _) in events.by_ref() {
            match event {
                Event::End(TagEnd::Heading(_)) => break,
                Event::Text(v) | Event::Code(v) | Event::InlineMath(v) => visible.push_str(&v),
                Event::SoftBreak | Event::HardBreak => visible.push(' '),
                _ => {}
            }
        }
        let raw = body[span].trim_end_matches(['\n', '\r']);
        let underline = raw
            .contains('\n')
            .then(|| row + raw.bytes().filter(|&b| b == b'\n').count());
        let source_title = if underline.is_none() {
            heading(raw.trim_start())
                .map(|(_, title)| atx_title(title).to_owned())
                .unwrap_or_else(|| visible.clone())
        } else {
            visible.clone()
        };
        let title = if source_title.contains("[[") {
            crate::markup::plain_title(&source_title, 0, &[], &[])
        } else {
            visible.trim().to_owned()
        };
        // A new list item or sibling quote cannot inherit the last heading
        // from the previous container. Nested levels restart within each item.
        while let Some(&(scope, index)) = active.last() {
            let prev = &mut nested[index];
            if prev.end <= row {
                active.pop();
            } else if scope == container.start && prev.level >= level {
                prev.heading.end = row;
                active.pop();
            } else {
                break;
            }
        }
        let depth = base_depth + active.len();
        active.push((container.start, nested.len()));
        nested.push(NavigationHeading {
            heading: Heading {
                row,
                end,
                level,
                depth,
                title,
                source_title,
                underline,
            },
            nested: true,
        });
    }
    if !nested.is_empty() {
        result.extend(nested);
        result.sort_by_key(|h| h.row);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_fragments_follow_suggestions_without_shadowing_existing_sections() {
        let src = "# Intro\n> ## Same\n> ### Cost 50%\n> text\n\n- ## Item\n- ## Next\n\n# Same\n";
        assert_eq!(fragment_range(src, "#Same"), Some(8..9));
        assert_eq!(fragment_range(src, "#Intro#Same"), Some(1..4));
        assert_eq!(fragment_range(src, "#Cost%2050%25"), Some(2..4));
        assert_eq!(fragment_range(src, "#Item"), Some(5..6));
        let suggestions = crate::suggest::fragments(src, false, "");
        assert!(
            suggestions
                .iter()
                .any(|(address, _, _)| address == "#Intro#Same")
        );
        for (address, _, rows) in suggestions {
            assert_eq!(fragment_range(src, &address), Some(rows));
        }
    }

    #[test]
    fn nested_navigation_preserves_section_move_boundaries() {
        let src = "---\r\ntitle: T\r\n---\r\n# Root\r\n> ## Quoted\r\n> ### Child\r\n> text\r\n\r\n- ## First\r\n- ## Second\r\n\r\n# End\r\n";
        let entries = navigation_outline(src);
        let rows: Vec<_> = entries.iter().map(|h| (h.row, h.depth, h.nested)).collect();
        assert_eq!(
            rows,
            [
                (3, 0, false),
                (4, 1, true),
                (5, 2, true),
                (8, 1, true),
                (9, 1, true),
                (11, 0, false)
            ]
        );
        assert!(entries[3].end <= entries[4].row);
        let sections = outline(src);
        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].end, 11);
    }

    #[test]
    fn nested_setext_ignores_code_and_keeps_enclosing_scope() {
        let src =
            "> **Topic**\n> ===\n> text\n> ## Child\n> ~~~\n> # Fake\n> ~~~\n> # Next\n\nOutside";
        let entries = navigation_outline(src);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].title, "Topic");
        assert_eq!(entries[0].underline, Some(1));
        assert_eq!(entries[0].end, 7);
        assert_eq!(entries[1].end, 7);
        assert_eq!(entries[2].depth, 0);
        assert!(entries[2].end <= 9);
    }
}
