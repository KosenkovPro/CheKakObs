use crate::{Format, Result, graph, markup, properties};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::ops::Range;

/// One replacement for the editor undo stack. All positions are UTF-8 bytes.
#[derive(Debug)]
pub struct FormatEdit {
    pub range: Range<usize>,
    pub text: String,
    pub selections: Vec<(Range<usize>, bool)>,
}

struct Span {
    outer: Range<usize>,
    inner: Range<usize>,
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn marker(style: Format, text: &str) -> String {
    match style {
        Format::Strong => "**".into(),
        Format::Emphasis => "*".into(),
        Format::Strike => "~~".into(),
        Format::Highlight => "==".into(),
        Format::Code => {
            let mut run = 0;
            let mut n = 1;
            for b in text.bytes() {
                if b == b'`' {
                    run += 1;
                    n = n.max(run + 1)
                } else {
                    run = 0
                }
            }
            "`".repeat(n)
        }
    }
}

// Remove one level. A selection inside a phrase keeps the original marker
// on each remaining fragment, with spaces outside the delimiter pairs.
fn remove_style(
    src: &str,
    span: &Span,
    target: &Range<usize>,
    style: Format,
) -> Result<(String, Range<usize>)> {
    let content = &src[span.inner.clone()];
    if *target == span.outer || *target == span.inner {
        return Ok((content.into(), 0..content.len()));
    }
    let from = target.start - span.inner.start;
    let to = target.end - span.inner.start;
    if target.is_empty() {
        return Ok((content.into(), from..from));
    }
    let left = &content[..from];
    let right = &content[to..];
    if left == right && matches!(left, "*" | "**" | "_" | "__" | "~~" | "==") {
        return Ok((content.into(), from..to));
    }
    if style == Format::Code
        || left.contains(['*', '_', '~', '`', '=', '\n'])
        || right.contains(['*', '_', '~', '`', '=', '\n'])
    {
        return Err("Выделите весь фрагмент со сложной разметкой".into());
    }
    let delimiter = &src[span.outer.start..span.inner.start];
    let a = left.trim_end();
    let b = right.trim_start();
    if delimiter.starts_with('_') && ((!a.is_empty() && a == left) || (!b.is_empty() && b == right))
    {
        return Err("Для подчёркиваний выделите целые слова".into());
    }
    let mut result = String::new();
    if !a.is_empty() {
        result.push_str(delimiter);
        result.push_str(a);
        result.push_str(delimiter);
    }
    result.push_str(&left[a.len()..]);
    let pos = result.len();
    result.push_str(&src[target.clone()]);
    result.push_str(&right[..right.len() - b.len()]);
    if !b.is_empty() {
        result.push_str(delimiter);
        result.push_str(b);
        result.push_str(delimiter);
    }
    Ok((result, pos..pos + target.len()))
}

pub fn toggle_format(
    src: &str,
    selections: &[(Range<usize>, bool)],
    style: Format,
) -> Result<FormatEdit> {
    let body = properties::body(src);
    let base = src.len() - body.len();
    let mut spans = Vec::new();
    let mut protected = Vec::new();
    for (event, range) in Parser::new_ext(body, Options::ENABLE_STRIKETHROUGH).into_offset_iter() {
        let outer = base + range.start..base + range.end;
        let width = match event {
            Event::Start(Tag::Strong) if style == Format::Strong => 2,
            Event::Start(Tag::Emphasis) if style == Format::Emphasis => 1,
            Event::Start(Tag::Strikethrough)
                if style == Format::Strike && body[range].starts_with("~~") =>
            {
                2
            }
            Event::Start(Tag::CodeBlock(_)) => {
                protected.push(outer);
                continue;
            }
            Event::Code(code) => {
                protected.push(outer.clone());
                if style != Format::Code || src[outer.clone()].contains('\n') {
                    continue;
                }
                let n = src[outer.clone()]
                    .bytes()
                    .take_while(|b| *b == b'`')
                    .count();
                n + usize::from(outer.len() > 2 * n + code.len())
            }
            _ => continue,
        };
        if outer.len() >= 2 * width {
            spans.push(Span {
                inner: outer.start + width..outer.end - width,
                outer,
            });
        }
    }
    if style == Format::Highlight {
        for r in markup::highlights(body) {
            spans.push(Span {
                outer: base + r.start..base + r.end,
                inner: base + r.start + 2..base + r.end - 2,
            });
        }
    }
    let links: Vec<_> = graph::inline_links(body)
        .map(|(r, _, _)| base + r.start..base + r.end)
        .collect();
    let mut edits = Vec::new();
    for (index, (range, _)) in selections.iter().enumerate() {
        let value = src.get(range.clone()).ok_or("Недопустимое выделение")?;
        crate::templates::check_body_position(src, range.start)?;
        if !value.is_empty() && value.trim().is_empty() {
            return Err("Выделите текст".into());
        }
        let start = range.start + value.len() - value.trim_start().len();
        let end = range.end - (value.len() - value.trim_end().len());
        let target = start..end;
        if links
            .iter()
            .any(|r| overlaps(&target, r) && (target.start > r.start || target.end < r.end))
        {
            return Err("Выделите ссылку целиком".into());
        }
        let text = &src[target.clone()];
        let existing = spans
            .iter()
            .filter(|s| {
                s.outer == target
                    || s.inner == target
                    || (s.inner.start <= start && end <= s.inner.end)
            })
            .min_by_key(|s| s.outer.len());
        let (outer, replacement, selection) = if let Some(span) = existing {
            if style != Format::Code
                && protected
                    .iter()
                    .any(|r| overlaps(&target, r) && (target.start > r.start || target.end < r.end))
            {
                return Err("Не меняйте разметку внутри кода".into());
            }
            let (replacement, selected) = remove_style(src, span, &target, style)?;
            (span.outer.clone(), replacement, selected)
        } else {
            if protected.iter().any(|r| overlaps(&target, r)) {
                return Err("Не меняйте разметку внутри кода".into());
            }
            if text.contains('\n') && matches!(style, Format::Highlight | Format::Code) {
                return Err("Выделите текст в одной строке".into());
            }
            if src[..start]
                .bytes()
                .rev()
                .take_while(|b| *b == b'\\')
                .count()
                % 2
                == 1
            {
                return Err("Начало выделения экранировано".into());
            }
            let mark = marker(style, text);
            let pad = if style == Format::Code && (text.starts_with('`') || text.ends_with('`')) {
                " "
            } else {
                ""
            };
            let offset = mark.len() + pad.len();
            (
                target,
                format!("{mark}{pad}{text}{pad}{mark}"),
                offset..offset + text.len(),
            )
        };
        if links
            .iter()
            .any(|r| overlaps(&outer, r) && (outer.start > r.start || outer.end < r.end))
        {
            return Err("Выделите ссылку целиком".into());
        }
        edits.push((outer, replacement, selection, index));
    }
    combine(src, selections, edits)
}
pub(super) type Patch = (Range<usize>, String, Range<usize>, usize);
pub(super) fn combine(
    src: &str,
    selections: &[(Range<usize>, bool)],
    mut edits: Vec<Patch>,
) -> Result<FormatEdit> {
    edits.sort_by_key(|(r, ..)| r.start);
    let start = edits.first().ok_or("Нет курсора")?.0.start;
    let mut cursor = start;
    let mut text = String::new();
    let mut selections = selections.to_vec();
    for (r, replace, selected, i) in edits {
        if r.start < cursor {
            return Err("Области форматирования пересекаются".into());
        }
        text.push_str(&src[cursor..r.start]);
        let pos = start + text.len();
        selections[i].0 = pos + selected.start..pos + selected.end;
        text.push_str(&replace);
        cursor = r.end;
    }
    Ok(FormatEdit {
        range: start..cursor,
        text,
        selections,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn apply(src: &str, edit: &FormatEdit) -> String {
        let mut out = src.to_owned();
        out.replace_range(edit.range.clone(), &edit.text);
        out
    }

    #[test]
    fn styles_toggle_at_utf8_offsets_and_preserve_direction() {
        let src = "  ё 🧭  ";
        for (style, mark) in [
            (Format::Strong, "**"),
            (Format::Emphasis, "*"),
            (Format::Strike, "~~"),
            (Format::Code, "`"),
            (Format::Highlight, "=="),
        ] {
            let edit = toggle_format(src, &[(0..src.len(), true)], style).unwrap();
            let formatted = apply(src, &edit);
            assert_eq!(formatted, format!("  {mark}ё 🧭{mark}  "));
            assert_eq!(&formatted[edit.selections[0].0.clone()], "ё 🧭");
            assert!(edit.selections[0].1);
            let restored = toggle_format(&formatted, &edit.selections, style).unwrap();
            assert_eq!(apply(&formatted, &restored), src);
        }
    }

    #[test]
    fn one_patch_for_multiple_cursors_in_original_order() {
        let src = "one and two";
        let edit = toggle_format(src, &[(8..11, true), (0..3, false)], Format::Strong).unwrap();
        assert_eq!(apply(src, &edit), "**one** and **two**");
        assert_eq!(edit.selections, [(14..17, true), (2..5, false)]);
        let cursor = toggle_format("a b", &[(2..2, false)], Format::Emphasis).unwrap();
        assert_eq!(apply("a b", &cursor), "a **b");
        assert_eq!(cursor.selections, [(3..3, false)]);
        let edit = toggle_format("__word__", &[(4..4, false)], Format::Strong).unwrap();
        assert_eq!(edit.text, "word");
        assert_eq!(edit.selections, [(2..2, false)]);
    }

    #[test]
    fn refuses_unsafe_or_overlapping_ranges() {
        for (text, range) in [
            ("---\nkey: 007\n---\nbody", 6..9),
            ("---\nkey: a", 7..8),
            ("`word`", 2..3),
            ("~~~\nword\n~~~", 4..8),
            ("[[abc]]", 3..4),
            ("ё", 1..2),
            ("\\word", 1..5),
        ] {
            assert!(
                toggle_format(text, &[(range, false)], Format::Strong).is_err(),
                "{text}"
            );
        }
        assert!(toggle_format("abcd", &[(0..2, false), (1..4, false)], Format::Strong).is_err());
    }

    #[test]
    fn highlight_and_nested_code_roundtrip() {
        let text = "a`b";
        let code = toggle_format(text, &[(0..3, false)], Format::Code).unwrap();
        assert_eq!(code.text, "``a`b``");
        assert_eq!(
            toggle_format(&code.text, &code.selections, Format::Code)
                .unwrap()
                .text,
            text
        );
        let source = "==**жирный**== и `==код==` и \\==x==\n===\n";
        let output = markup::Markup::parse(source, 0).render(source, 0, String::new(), vec![]);
        assert_eq!(output.text, "жирный и ==код== и ==x==\n===\n");
        assert_eq!(
            output
                .formats
                .iter()
                .filter(|(_, style)| *style == Format::Highlight)
                .count(),
            1
        );
        assert!(
            output
                .formats
                .contains(&(0.."жирный".len(), Format::Highlight))
        );
        assert!(
            output
                .formats
                .contains(&(0.."жирный".len(), Format::Strong))
        );
    }

    #[test]
    fn save_keeps_bom_crlf_and_yaml() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Note.md");
        let raw = "\u{feff}---\r\nid: 007 # не менять\r\n---\r\nтекст\r\n";
        std::fs::write(&file, raw).unwrap();
        let vault = crate::Vault::open(dir.path()).unwrap();
        let note = vault.read("Note.md").unwrap();
        let i = note.text.find("текст").unwrap();
        let edit =
            toggle_format(&note.text, &[(i..i + "текст".len(), false)], Format::Strong).unwrap();
        vault
            .save("Note.md", &note.rev, &apply(&note.text, &edit))
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(file).unwrap(),
            raw.replace("текст", "**текст**")
        );
    }
}

#[cfg(test)]
mod nested_tests {
    use super::*;
    fn change(src: &str, needle: &str, style: Format) -> String {
        let i = src.find(needle).unwrap();
        let e = toggle_format(src, &[(i..i + needle.len(), true)], style).unwrap();
        let mut out = src.to_owned();
        out.replace_range(e.range, &e.text);
        assert_eq!(&out[e.selections[0].0.clone()], needle);
        assert!(e.selections[0].1);
        out
    }
    #[test]
    fn remove_inside_phrase() {
        assert_eq!(
            change("**первая и третья**", "и", Format::Strong),
            "**первая** и **третья**"
        );
        assert_eq!(
            change("~~один два~~", "один", Format::Strike),
            "один ~~два~~"
        );
        assert_eq!(
            change("==один два==", "два", Format::Highlight),
            "==один== два"
        );
        assert_eq!(
            change("**один два**", "два", Format::Emphasis),
            "**один *два***"
        );
        assert!(toggle_format("**[[link]]**", &[(4..6, false)], Format::Strong).is_err());
    }
    #[test]
    fn toggle_one_of_two_nested_styles() {
        for (src, style, want) in [
            ("***тест***", Format::Strong, "*тест*"),
            ("***тест***", Format::Emphasis, "**тест**"),
            ("**_тест_**", Format::Strong, "_тест_"),
            ("==**тест**==", Format::Highlight, "**тест**"),
            ("**тест**", Format::Emphasis, "***тест***"),
        ] {
            assert_eq!(change(src, "тест", style), want);
        }
    }
}
