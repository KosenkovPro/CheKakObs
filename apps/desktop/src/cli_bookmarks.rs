use super::{Args, Output, Result, VaultReader, json};
use vault::{Bookmark, MarkItem, UiLanguage};

fn clean(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

pub(super) fn run(a: &Args, reader: &VaultReader, out: &mut Output<'_>) -> Result<()> {
    let kind = a.get("type");
    if let Some(value) = kind
        && !matches!(
            value,
            "file" | "folder" | "group" | "search" | "link" | "heading" | "block" | "graph"
        )
    {
        return Err("Неизвестный тип закладки".into());
    }
    let query = a.get("query").unwrap_or_default().to_lowercase();
    let mut parents: Vec<&str> = Vec::new();
    let rows = reader.bookmark_rows()?;
    let mut count = 0;
    for (i, row) in rows.iter().enumerate() {
        if row.depth > parents.len() {
            return Err("Повреждена вложенность закладок".into());
        }
        parents.truncate(row.depth);
        let (tag, target) = match &row.item {
            MarkItem::File(path) => ("file", path.clone()),
            MarkItem::Group(_) => ("group", String::new()),
            MarkItem::Target(mark) => {
                let tag = match mark {
                    Bookmark::Folder(_) => "folder",
                    Bookmark::Graph(_) => "graph",
                    Bookmark::Link(_) => "link",
                    Bookmark::Search { .. } => "search",
                    Bookmark::Heading { .. } => "heading",
                    Bookmark::Block { .. } => "block",
                };
                (tag, mark.display_label(UiLanguage::Ru))
            }
        };
        let title = if row.title.is_empty() {
            target.as_str()
        } else {
            &row.title
        };
        if kind.is_none_or(|k| k == tag)
            && (query.is_empty()
                || title.to_lowercase().contains(&query)
                || target.to_lowercase().contains(&query))
        {
            count += 1;
            let text = if out.json || out.total {
                String::new()
            } else if a.format == "tsv" {
                format!(
                    "{}\t{}\t{tag}\t{}\t{}\t{}",
                    i + 1,
                    row.depth,
                    clean(&parents.join(" / ")),
                    clean(title),
                    clean(&target)
                )
            } else {
                let label = if title == target || target.is_empty() {
                    clean(title)
                } else {
                    format!("{} · {}", clean(title), clean(&target))
                };
                if kind.is_some() || !query.is_empty() {
                    let prefix = if parents.is_empty() {
                        String::new()
                    } else {
                        format!("{} / ", clean(&parents.join(" / ")))
                    };
                    format!("{prefix}{label}")
                } else {
                    format!(
                        "{}{}{}",
                        "  ".repeat(row.depth),
                        if row.item.group() { "▾ " } else { "" },
                        label
                    )
                }
            };
            out.row(&text, || {
                json!({"index":i+1,"type":tag,"title":title,"customTitle":row.title,
                "groups":parents,"depth":row.depth,"folded":row.folded,"item":row.item})
            })?;
        }
        if row.item.group() {
            parents.push(&row.title);
        }
    }
    out.finish(count)
}
