use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};
use std::{ops::Range, sync::Arc};

#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub enum FigureKind {
    Inline,
    Display,
    Mermaid,
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct Figure {
    pub kind: FigureKind,
    pub source: Arc<str>,
}
#[derive(Debug)]
pub struct FigureSpan {
    pub range: Range<usize>,
    pub first: usize,
    pub last: usize,
    /// Standalone block header, excluding the line break. Safe to replace
    /// only when a successfully rendered image is available.
    pub header: Option<Range<usize>>,
    pub figure: Figure,
}

pub fn figures(src: &str) -> Vec<FigureSpan> {
    let body = crate::properties::body(src);
    if (!body.contains('$') && !body.contains("mermaid"))
        || (src.starts_with("---\n") && body.len() == src.len())
    {
        return vec![];
    }
    let offset = src.len() - body.len();
    let mut previous = 0;
    let mut row = 0;
    let mut result = Vec::new();
    for (event, span) in Parser::new_ext(body, Options::ENABLE_MATH).into_offset_iter() {
        if span.len() > 16384 {
            continue;
        }
        let raw = body[span.clone()].trim_end_matches(['\n', '\r']);
        let (kind, source) = match event {
            Event::InlineMath(_)
                if raw.len() > 2
                    && raw.starts_with('$')
                    && raw.ends_with('$')
                    && !raw.contains(['\n', '`']) =>
            {
                (FigureKind::Inline, &raw[1..raw.len() - 1])
            }
            Event::DisplayMath(_)
                if raw.len() >= 4 && raw.starts_with("$$") && raw.ends_with("$$") =>
            {
                (FigureKind::Display, &raw[2..raw.len() - 2])
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info)))
                if info.split_whitespace().next() == Some("mermaid") =>
            {
                let Some((open, rest)) = raw.split_once('\n') else {
                    continue;
                };
                let Some((content, close)) = rest.rsplit_once('\n') else {
                    continue;
                };
                let marker = open.as_bytes()[0];
                let len = open.bytes().take_while(|c| *c == marker).count();
                if len < 3 || close.trim().len() < len || !close.trim().bytes().all(|c| c == marker)
                {
                    continue;
                }
                (FigureKind::Mermaid, content)
            }
            _ => continue,
        };
        let start = offset + span.start;
        if start < previous || source.trim().is_empty() {
            continue;
        }
        let end = start + raw.len();
        if raw.contains('\n')
            && (!src[..start].rsplit('\n').next().unwrap().trim().is_empty()
                || !src[end..].split('\n').next().unwrap().trim().is_empty())
        {
            continue;
        }
        row += src[previous..start].bytes().filter(|b| *b == b'\n').count();
        previous = start;
        let header = if kind != FigureKind::Inline {
            let prefix = src[..start].rsplit('\n').next().unwrap();
            let suffix = src[end..].split('\n').next().unwrap();
            (prefix.trim().is_empty() && suffix.trim().is_empty()).then(|| {
                let end = raw.find('\n').map_or(end + suffix.len(), |i| start + i);
                start - prefix.len()..end
            })
        } else {
            None
        };
        result.push(FigureSpan {
            header,
            range: start..end,
            first: row,
            last: row + raw.bytes().filter(|b| *b == b'\n').count(),
            figure: Figure {
                kind,
                source: Arc::from(source.trim()),
            },
        });
        if result.len() == 256 {
            break;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    const SRC: &str = "---\nx: $a$\n---\n\nПуть $x^2$ и $y$.\n\n$$\n\\frac{1}{2}\n$$\n\n~~~mermaid\nflowchart LR\nA --> B\n~~~\n\n~~~rust\nlet x=\"$z$\";\n~~~\n\n'$' `$abc$`";
    #[test]
    fn block_projection_preserves_adjacent_text() {
        let src = "до $$x$$ после\n\n  $$y$$  \n\n~~~mermaid\nflowchart LR\nA-->B\n~~~";
        let spans = figures(src);
        assert_eq!(spans.len(), 3);
        assert!(spans[0].header.is_none());
        assert_eq!(&src[spans[1].header.clone().unwrap()], "  $$y$$  ");
        assert_eq!(&src[spans[2].header.clone().unwrap()], "~~~mermaid");
        assert_eq!(spans[2].range.end, src.len());
    }
    #[test]
    fn figures_ranges_and_reader() {
        let all = figures(SRC);
        assert_eq!(all.len(), 4, "{all:?}");
        assert_eq!(&SRC[all[0].range.clone()], "$x^2$");
        assert_eq!((all[2].first, all[2].last), (6, 8));
        assert_eq!(&*all[2].figure.source, r"\frac{1}{2}");
        assert_eq!(&*all[3].figure.source, "flowchart LR\nA --> B");
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("A.md"), SRC).unwrap();
        let rows = crate::Vault::open(d.path())
            .unwrap()
            .reading("A.md")
            .unwrap();
        let found = rows
            .iter()
            .flat_map(|r| r.spans.iter())
            .filter(|(_, t)| matches!(t, crate::Inline::Formula(_)))
            .count();
        assert_eq!(found, 3);
        assert_eq!(
            rows.iter()
                .filter_map(|r| r.code.as_ref()?.header.as_ref()?.diagram.as_ref())
                .count(),
            1
        );
        assert_eq!(std::fs::read_to_string(d.path().join("A.md")).unwrap(), SRC);
    }
    #[test]
    fn figures_exclude_code_escapes_and_unclosed_diagrams() {
        for raw in [
            "\\$x\\$",
            "~~~mermaid\nflowchart LR\nA-->B",
            "~~~\n$x$\n~~~",
            "---\na: $x$",
            "$$",
            "Цена $5 и $10",
        ] {
            assert!(figures(raw).is_empty(), "{raw}: {:?}", figures(raw));
        }
    }
}
