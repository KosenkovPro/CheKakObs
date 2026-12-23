use crate::{Format, Inline, ReadingLine, graph, markup::Markup, reading, references};

// Keep ranges in the displayed UTF-8 string. A card is a read-only excerpt:
// no task revision, transclusion, query execution or file access here.
pub(super) fn render(from: &str, raw: &str) -> ReadingLine {
    if !raw.contains(['*', '_', '~', '[', '=', '`', '#', '>', '-', '+', '\n', '\r']) {
        return ReadingLine {
            text: raw.to_owned(),
            ..Default::default()
        };
    }
    let mut result = ReadingLine::default();
    let mut blocks = Vec::new();
    let visible = references::scan_code(raw, Some(&mut blocks));
    let tasks = reading::visible_tasks(raw, &visible);
    let mut code = blocks.into_iter().peekable();
    let mut skip = 0;
    let mut first = true;
    for (row, (line, masked)) in raw.lines().zip(visible.lines()).enumerate() {
        if row < skip {
            continue;
        }
        if !first {
            result.text.push('\n')
        }
        first = false;
        let base = result.text.len();
        if code.peek().is_some_and(|b| b.start == row) {
            let block = code.next().unwrap();
            skip = block.end;
            result.text.push_str(block.text.trim_end_matches('\n'));
            if base < result.text.len() {
                result.formats.push((base..result.text.len(), Format::Code))
            }
            continue;
        }
        let trimmed = line.trim_start();
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        let heading = (1..=6).contains(&hashes) && trimmed[hashes..].starts_with([' ', '\t']);
        let (prefix, body) = if let Some(&(col, done)) = tasks.get(&row) {
            (if done { "☑ " } else { "☐ " }, line[col + 2..].trim_start())
        } else if heading {
            ("", trimmed[hashes..].trim_start())
        } else if let Some(quote) = trimmed.strip_prefix("> ") {
            ("│ ", quote)
        } else if ["- ", "* ", "+ "].iter().any(|p| trimmed.starts_with(p)) {
            ("• ", &trimmed[2..])
        } else {
            ("", line)
        };
        let visible = &masked[line.len() - body.len()..];
        let tokens = graph::visible_links(body, visible)
            .filter_map(|(range, _, target)| {
                if body[..range.start].ends_with('!') || target.is_empty() {
                    return None;
                }
                let label = graph::inline_label(&body[range.clone()], target);
                if label.is_empty() {
                    return None;
                }
                Some((
                    range,
                    label,
                    Inline::Link {
                        from: from.to_owned(),
                        target: target.to_owned(),
                    },
                ))
            })
            .collect();
        let out = Markup::parse(body, 0).render(body, 0, prefix.into(), tokens);
        result.text.push_str(&out.text);
        if heading && !out.text.is_empty() {
            result
                .formats
                .push((base..result.text.len(), Format::Strong));
        }
        result.formats.extend(
            out.formats
                .into_iter()
                .map(|(r, f)| (base + r.start..base + r.end, f)),
        );
        result.spans.extend(
            out.spans
                .into_iter()
                .map(|(r, a)| (base + r.start..base + r.end, a)),
        );
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn styled_alias_ranges_are_display_bytes() {
        let line = render("A.canvas", "# _Порт_\n🎯 **[[Б|Волна]]**");
        assert_eq!(line.text, "Порт\n🎯 Волна");
        let (r, _) = &line.spans[0];
        assert_eq!(&line.text[r.clone()], "Волна");
        assert!(line.formats.contains(&(r.clone(), Format::Strong)));
        assert!(line.formats.contains(&(0.."Порт".len(), Format::Emphasis)));
        assert!(line.formats.contains(&(0.."Порт".len(), Format::Strong)));
    }
    #[test]
    fn markdown_in_canvas_is_inert_except_for_explicit_links() {
        let line = render(
            "Порт/A.canvas",
            "# Маяк\r\n- [x] **Готово**\r\n- _волна_ ~~мель~~ ==свет==\r\n> [[Б|Берег]] и [там](C.md)\r\n`[[Код]]`\r\n```query\r\n[[Запрос]]\r\n```",
        );
        assert_eq!(
            line.text,
            "Маяк\n☑ Готово\n• волна мель свет\n│ Берег и там\n[[Код]]\n[[Запрос]]"
        );
        assert_eq!(line.spans.len(), 2);
        for ((r, action), (label, dest)) in line
            .spans
            .iter()
            .zip([("Берег", "Б|Берег"), ("там", "C.md")])
        {
            assert_eq!(&line.text[r.clone()], label);
            assert!(
                matches!(action,Inline::Link{from,target} if from=="Порт/A.canvas" && target==dest)
            );
        }
        assert_eq!(
            line.formats
                .iter()
                .map(|(r, f)| (&line.text[r.clone()], *f))
                .collect::<Vec<_>>(),
            [
                ("Маяк", Format::Strong),
                ("Готово", Format::Strong),
                ("волна", Format::Emphasis),
                ("мель", Format::Strike),
                ("свет", Format::Highlight),
                ("[[Код]]", Format::Code),
                ("[[Запрос]]", Format::Code)
            ]
        );
        assert!(line.task.is_none());
    }
}
