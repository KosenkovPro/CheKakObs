use super::*;

pub(crate) fn path(item: &MarkItem) -> Option<&str> {
    match item {
        MarkItem::Target(Bookmark::Folder(folder)) => Some(folder),
        _ => open::note_path(item),
    }
}

pub(crate) fn available<'a>(d: &Desk, item: &'a MarkItem) -> Option<&'a str> {
    let path = path(item)?;
    (d.workspace.files_enabled
        && d.v
            .expand_explorer_path(path, &mut Default::default(), d.workspace.show_other_files)
            .is_ok())
    .then_some(path)
}

pub(crate) fn icon(item: &MarkItem) -> Icon {
    match item {
        MarkItem::File(path) if path.ends_with(".canvas") => Icon::Canvas,
        MarkItem::File(path) if path.ends_with(".base") => Icon::Table,
        MarkItem::File(_) => Icon::File,
        MarkItem::Group(_) | MarkItem::Target(Bookmark::Folder(_)) => Icon::Folder,
        MarkItem::Target(Bookmark::Link(_)) => Icon::Globe,
        MarkItem::Target(Bookmark::Search { .. }) => Icon::Search,
        MarkItem::Target(Bookmark::Heading { .. }) => Icon::Outline,
        MarkItem::Target(Bookmark::Block { .. }) => Icon::CopyBlock,
        MarkItem::Target(Bookmark::Graph(_)) => Icon::Graph,
    }
}

pub(super) fn menu(
    menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    source: &mark_edit::Drag,
    window: Option<AnyWindowHandle>,
    lang: vault::UiLanguage,
) -> PopupMenu {
    let desk = desk.clone();
    let source = source.clone();
    menu.item(
        PopupMenuItem::new(lang.text("Показать в дереве файлов", "Reveal in file explorer"))
            .on_click(move |_, w, cx| {
                let Some(owner) = desk.upgrade() else { return };
                let d = owner.read(cx);
                if !d.valid_mark_drag(&source)
                    || d.jump_busy(cx)
                    || d.mcp_dialog_open()
                    || cx.has_active_drag()
                {
                    return;
                }
                let Some(path) = available(d, &source.item) else {
                    return;
                };
                if let Some(h) = window {
                    if h != w.window_handle() || !d.has_window(h) {
                        return;
                    }
                    if let Ok(view) = Root::read(w, cx)
                        .view()
                        .clone()
                        .downcast::<popout::Popout>()
                    {
                        view.update(cx, |p, cx| {
                            let _ = p.reveal_bookmark(path, w, cx);
                        });
                    }
                } else if d.left && d.bookmarks {
                    owner.update(cx, |d, cx| {
                        d.reveal_tree_path(path.to_owned(), w, cx);
                        cx.notify();
                    });
                }
            }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tree_target_uses_the_container_of_a_text_anchor() {
        let heading = MarkItem::Target(Bookmark::Heading {
            path: "Планы/Июнь.md".into(),
            trail: vec!["Дни".into()],
            nested: false,
            occurrence: 2,
        });
        let block = MarkItem::Target(Bookmark::Block {
            path: "Планы/Июнь.md".into(),
            id: "days".into(),
        });
        for item in [heading, block] {
            assert_eq!(path(&item), Some("Планы/Июнь.md"));
        }
        assert_eq!(
            path(&MarkItem::Target(Bookmark::Folder("Планы/".into()))),
            Some("Планы/")
        );
        assert_eq!(
            path(&MarkItem::Target(Bookmark::Search {
                term: "Планы/Июнь.md".into(),
                case_sensitive: false
            })),
            None
        );
        assert!(path(&MarkItem::Group(1)).is_none());
        assert!(
            path(&MarkItem::Target(Bookmark::Link(
                "https://example.org/a.md".into()
            )))
            .is_none()
        );
    }
}
