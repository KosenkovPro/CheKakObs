use super::*;
use vault::{MarkRow, UiLanguage};

pub(crate) fn label(row: &MarkRow, lang: UiLanguage) -> String {
    if !row.title.is_empty() {
        return row.title.clone();
    }
    match &row.item {
        MarkItem::File(path) => path.strip_suffix(".md").unwrap_or(path).to_owned(),
        MarkItem::Target(Bookmark::Link(url) | Bookmark::Folder(url)) => url.clone(),
        MarkItem::Target(Bookmark::Search {
            term,
            case_sensitive,
        }) => {
            if *case_sensitive {
                format!("Aa · {term}")
            } else {
                term.clone()
            }
        }
        MarkItem::Target(mark) => target_label(mark, lang),
        MarkItem::Group(_) => row.title.clone(),
    }
}

// Only exact stored values. A heading breadcrumb need not resolve uniquely
// as a wiki link, so offer the path and the heading separately.
fn parts(item: &MarkItem) -> impl Iterator<Item = (&'static str, &str)> {
    let path = match item {
        MarkItem::File(p)
        | MarkItem::Target(
            Bookmark::Folder(p)
            | Bookmark::Heading { path: p, .. }
            | Bookmark::Block { path: p, .. },
        ) => Some(("path", p.as_str())),
        _ => None,
    };
    let value = match item {
        MarkItem::Target(Bookmark::Link(url)) => Some(("url", url.as_str())),
        MarkItem::Target(Bookmark::Search { term, .. }) => Some(("query", term.as_str())),
        MarkItem::Target(Bookmark::Graph(graph)) => {
            Some(("query", graph.state().options.query.as_str()))
        }
        MarkItem::Target(Bookmark::Heading { trail, .. }) => {
            trail.last().map(|h| ("heading", h.as_str()))
        }
        MarkItem::Target(Bookmark::Block { id, .. }) => Some(("blockId", id.as_str())),
        _ => None,
    };
    path.into_iter().chain(value).filter(|(_, s)| !s.is_empty())
}

pub(crate) fn copy_parts(item: &MarkItem) -> Vec<&'static str> {
    parts(item).map(|(key, _)| key).chain(["label"]).collect()
}

pub(crate) fn copy_default(row: &MarkRow, lang: UiLanguage, cx: &mut App) {
    let part = parts(&row.item).next().map_or("label", |(key, _)| key);
    copy(row, lang, part, cx);
}

pub(crate) fn copy(row: &MarkRow, lang: UiLanguage, part: &str, cx: &mut App) -> bool {
    let value = match part {
        "label" => label(row, lang),
        _ => {
            let Some((_, text)) = parts(&row.item).find(|(key, _)| *key == part) else {
                return false;
            };
            text.to_owned()
        }
    };
    if value.is_empty() {
        return false;
    }
    cx.write_to_clipboard(ClipboardItem::new_string(value));
    true
}

pub(super) fn menu(
    mut menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    source: &mark_edit::Drag,
    window: Option<AnyWindowHandle>,
    lang: UiLanguage,
) -> PopupMenu {
    for part in copy_parts(&source.item) {
        let title = match part {
            "path" => lang.text("Скопировать путь", "Copy path"),
            "url" => lang.text("Скопировать адрес", "Copy URL"),
            "query" => lang.text("Скопировать запрос", "Copy query"),
            "heading" => lang.text("Скопировать заголовок", "Copy heading"),
            "blockId" => lang.text("Скопировать идентификатор блока", "Copy block ID"),
            _ => lang.text("Скопировать название", "Copy display name"),
        };
        let desk = desk.clone();
        let source = source.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
            let Some(owner) = desk.upgrade() else { return };
            let d = owner.read(cx);
            if !d.valid_mark_drag(&source)
                || d.jump_busy(cx)
                || d.mcp_dialog_open()
                || window.is_some_and(|h| h != w.window_handle() || !d.has_window(h))
            {
                return;
            }
            let Some(rows) = source.snapshot.upgrade() else {
                return;
            };
            if let Some((_, row)) = rows.rows.iter().find(|(_, r)| r.item == source.item) {
                copy(row, d.appearance.language, part, cx);
            }
        }));
    }
    menu.separator()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stored_targets_and_labels_are_independent() {
        let mut row = MarkRow {
            item: MarkItem::File("notes/a.md.md".into()),
            title: String::new(),
            depth: 0,
            folded: false,
        };
        assert_eq!(label(&row, UiLanguage::default()), "notes/a.md");
        assert_eq!(parts(&row.item).next(), Some(("path", "notes/a.md.md")));
        row.item = MarkItem::Target(Bookmark::Search {
            term: "file:Отчёт.md".into(),
            case_sensitive: true,
        });
        assert!(label(&row, UiLanguage::default()).ends_with("Отчёт.md"));
        row.title = "Отчёты".into();
        assert_eq!(label(&row, UiLanguage::default()), "Отчёты");
        assert_eq!(parts(&row.item).next(), Some(("query", "file:Отчёт.md")));
        row.item = MarkItem::Target(Bookmark::Heading {
            path: "a.md".into(),
            trail: vec!["A".into(), "Б".into()],
            nested: false,
            occurrence: 1,
        });
        assert_eq!(
            parts(&row.item).collect::<Vec<_>>(),
            [("path", "a.md"), ("heading", "Б")]
        );
        assert_eq!(copy_parts(&MarkItem::Group(1)), ["label"]);
    }
}
