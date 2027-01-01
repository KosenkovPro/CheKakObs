use crate::{Format, Result, markup, properties};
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
    style: Format,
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

mod split;

struct Group<P = Vec<(usize, Range<usize>)>> {
    outer: Range<usize>,
    text: String,
    positions: P,
}

fn empty_pair(src: &str, at: usize, style: Format, spans: &[Span]) -> Option<Range<usize>> {
    let mark = marker(style, "");
    let range = at.checked_sub(mark.len())?..at + mark.len();
    let token = src.get(range.clone())?;
    if !token.starts_with(&mark) || !token.ends_with(&mark) {
        return None;
    }
    let ch = mark.as_bytes()[0];
    if src.as_bytes().get(range.end) == Some(&ch)
        || src.as_bytes()[..range.start].last() == Some(&ch)
        || src[..range.start]
            .bytes()
            .rev()
            .take_while(|&b| b == b'\\')
            .count()
            % 2
            == 1
        || spans.iter().any(|s| {
            overlaps(&range, &s.outer) && (range.start < s.inner.start || range.end > s.inner.end)
        })
    {
        return None;
    }
    Some(range)
}

pub fn toggle_format(
    src: &str,
    selections: &[(Range<usize>, bool)],
    style: Format,
) -> Result<FormatEdit> {
    let first = selections
        .iter()
        .map(|(r, _)| r.start)
        .min()
        .ok_or("Нет курсора")?;
    crate::templates::check_body_position(src, first)?;
    let body = properties::body(src);
    let base = src.len() - body.len();
    let mut spans = Vec::new();
    let mut protected = Vec::new();
    for (event, range) in Parser::new_ext(body, Options::ENABLE_STRIKETHROUGH).into_offset_iter() {
        let outer = base + range.start..base + range.end;
        let (kind, width) = match event {
            Event::Start(Tag::Strong) => (Format::Strong, 2),
            Event::Start(Tag::Emphasis) => (Format::Emphasis, 1),
            Event::Start(Tag::Strikethrough) if body[range].starts_with("~~") => {
                (Format::Strike, 2)
            }
            Event::Start(Tag::CodeBlock(_)) => {
                protected.push(outer);
                continue;
            }
            Event::Code(code) => {
                protected.push(outer.clone());
                let Some(width) = markup::code_delimiter(&src[outer.clone()], &code) else {
                    continue;
                };
                (Format::Code, width)
            }
            _ => continue,
        };
        if outer.len() >= 2 * width {
            spans.push(Span {
                style: kind,
                inner: outer.start + width..outer.end - width,
                outer,
            });
        }
    }
    if body.contains("==") {
        for r in markup::highlights(body) {
            spans.push(Span {
                style: Format::Highlight,
                outer: base + r.start..base + r.end,
                inner: base + r.start + 2..base + r.end - 2,
            });
        }
    }
    let defined = crate::defined_links::Defined::parse(src);
    let links: Vec<_> = defined
        .merge(src, &crate::references::mask_code(src), false)
        .into_iter()
        .map(|(range, ..)| range)
        .collect();
    let mut edits = Vec::new();
    let mut removals = std::collections::BTreeMap::<usize, Vec<(usize, Range<usize>)>>::new();
    for (index, (range, _)) in selections.iter().enumerate() {
        let value = src.get(range.clone()).ok_or("Недопустимое выделение")?;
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
        if defined.overlaps(&target) {
            return Err("Не меняйте форматирование внутри определения ссылки".into());
        }
        let text = &src[target.clone()];
        if target.is_empty()
            && let Some(pair) = empty_pair(src, start, style, &spans)
            && !links.iter().chain(&protected).any(|r| overlaps(r, &pair))
        {
            edits.push(Group {
                outer: pair,
                text: String::new(),
                positions: vec![(index, 0..0)],
            });
            continue;
        }
        let existing = spans
            .iter()
            .enumerate()
            .filter(|(_, s)| s.style == style)
            .filter(|(_, s)| {
                s.outer == target
                    || s.inner == target
                    || (s.inner.start <= start && end <= s.inner.end)
            })
            .min_by_key(|(_, s)| s.outer.len());
        if let Some((id, span)) = existing {
            if style != Format::Code
                && protected
                    .iter()
                    .any(|r| overlaps(&target, r) && (target.start > r.start || target.end < r.end))
            {
                return Err("Не меняйте разметку внутри кода".into());
            }
            if links.iter().any(|r| {
                overlaps(&span.outer, r) && (span.outer.start > r.start || span.outer.end < r.end)
            }) {
                return Err("Выделите ссылку целиком".into());
            }
            removals.entry(id).or_default().push((index, target));
            continue;
        }
        {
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
            let selected = offset..offset + text.len();
            edits.push(Group {
                outer: target,
                text: format!("{mark}{pad}{text}{pad}{mark}"),
                positions: vec![(index, selected)],
            });
        }
    }
    for (id, targets) in removals {
        edits.push(split::remove(src, &spans[id], targets, &spans)?);
    }
    let edit = combine_groups(src, selections, edits)?;
    crate::delimiters::safe_result(src, edit)
}
pub(super) type Patch = (Range<usize>, String, Range<usize>, usize);
pub(super) fn combine(
    src: &str,
    selections: &[(Range<usize>, bool)],
    edits: Vec<Patch>,
) -> Result<FormatEdit> {
    combine_groups(
        src,
        selections,
        edits
            .into_iter()
            .map(|(outer, text, range, i)| Group {
                outer,
                text,
                positions: [(i, range)],
            })
            .collect(),
    )
}

fn combine_groups<P: IntoIterator<Item = (usize, Range<usize>)>>(
    src: &str,
    selections: &[(Range<usize>, bool)],
    mut edits: Vec<Group<P>>,
) -> Result<FormatEdit> {
    edits.sort_by_key(|g| g.outer.start);
    let start = edits.first().ok_or("Нет курсора")?.outer.start;
    let mut cursor = start;
    let mut text = String::new();
    let mut selections = selections.to_vec();
    for Group {
        outer: r,
        text: replace,
        positions,
    } in edits
    {
        if r.start < cursor {
            return Err("Области форматирования пересекаются".into());
        }
        text.push_str(&src[cursor..r.start]);
        let pos = start + text.len();
        for (i, selected) in positions {
            selections[i].0 = pos + selected.start..pos + selected.end;
        }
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
    fn split_nested_phrases_and_code() {
        for (src, style, want) in [
            (
                "**one _two three four_ five**",
                Format::Strong,
                "**one _two_** _three_ **_four_ five**",
            ),
            (
                "**one _three four_ five**",
                Format::Strong,
                "**one** _three_ **_four_ five**",
            ),
            (
                "**one _two three_ five**",
                Format::Strong,
                "**one _two_** _three_ **five**",
            ),
            (
                "==a **three** b==",
                Format::Highlight,
                "==a== **three** ==b==",
            ),
            ("`one three five`", Format::Code, "`one` three `five`"),
            ("``a`b three five``", Format::Code, "``a`b`` three `five`"),
        ] {
            assert_eq!(change(src, "three", style), want);
        }
    }

    #[test]
    fn split_shared_pair_in_cursor_order() {
        let src = "**ёж один 🧭 два конец** и ещё";
        let find = |s: &str| {
            let a = src.find(s).unwrap();
            a..a + s.len()
        };
        let selections = [
            (find("два"), true),
            (find("один"), false),
            (find("ещё"), true),
        ];
        let e = toggle_format(src, &selections, Format::Strong).unwrap();
        let mut out = src.to_owned();
        out.replace_range(e.range, &e.text);
        assert_eq!(out, "**ёж** один **🧭** два **конец** и **ещё**");
        for ((a, backwards), (b, after)) in selections.into_iter().zip(e.selections) {
            assert_eq!(backwards, after);
            assert_eq!(src[a], out[b]);
        }
        assert!(
            toggle_format("**abcd**", &[(2..5, false), (3..6, false)], Format::Strong).is_err()
        );
    }

    #[test]
    fn empty_pair_second_toggle_restores_cursor() {
        for style in [
            Format::Strong,
            Format::Emphasis,
            Format::Strike,
            Format::Highlight,
            Format::Code,
        ] {
            let original = "x y";
            let first = toggle_format(original, &[(2..2, false)], style).unwrap();
            let mut out = original.to_owned();
            out.replace_range(first.range, &first.text);
            let second = toggle_format(&out, &first.selections, style).unwrap();
            out.replace_range(second.range, &second.text);
            assert_eq!(out, original);
            assert_eq!(second.selections, [(2..2, false)]);
        }
        assert!(toggle_format("**---**", &[(2..5, false)], Format::Strong).is_err());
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
