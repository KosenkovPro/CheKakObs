use super::*;
use crate::search_panel::{SearchOpen, SearchPlace};

pub(crate) fn note_path(item: &MarkItem) -> Option<&str> {
    match item {
        MarkItem::File(path)
        | MarkItem::Target(Bookmark::Heading { path, .. } | Bookmark::Block { path, .. }) => {
            Some(path)
        }
        _ => None,
    }
}

pub(crate) fn extra_panes(d: &Desk, item: &MarkItem) -> &'static [(&'static str, SearchOpen)] {
    const NOTE: [(&str, SearchOpen); 4] = [
        ("tab", SearchOpen::Duplicate),
        (
            "right",
            SearchOpen::Place(SearchPlace::Split { down: false }),
        ),
        ("down", SearchOpen::Place(SearchPlace::Split { down: true })),
        ("window", SearchOpen::WINDOW),
    ];
    if note_path(item).is_some_and(|p| d.v.contains_note(p)) {
        &NOTE
    } else if let MarkItem::File(path) = item {
        const TAB_WINDOW: [(&str, SearchOpen); 2] = [NOTE[0], NOTE[3]];
        if d.can_split_quick_file(path) {
            if d.can_open_document_tab(path) {
                &NOTE
            } else {
                &NOTE[1..]
            }
        } else if d.can_open_document_tab(path) {
            &TAB_WINDOW
        } else if d.tree_window_available(path) {
            &NOTE[3..]
        } else {
            &[]
        }
    } else {
        &[]
    }
}

pub(crate) fn supports(d: &Desk, item: &MarkItem, open: SearchOpen) -> bool {
    extra_panes(d, item).iter().any(|(_, pane)| *pane == open)
}

pub(crate) fn position(
    mark: &Bookmark,
    text: &str,
) -> vault::Result<(u32, std::ops::Range<usize>)> {
    let row = mark.row(text)?;
    let at = if row == 0 {
        0
    } else {
        text.match_indices('\n')
            .nth(row as usize - 1)
            .map(|(i, _)| i + 1)
            .ok_or("Положение закладки изменилось")?
    };
    Ok((row, at..at))
}

pub(crate) fn request(a: &serde_json::Value) -> Result<SearchOpen, &'static str> {
    if a.get("duplicate").is_some_and(|v| !v.is_boolean()) {
        return Err("Invalid duplicate flag");
    }
    if a.get("paneType").is_some() && a.get("duplicate").is_some() {
        return Err("Choose paneType or duplicate");
    }
    match a.get("paneType") {
        None if a["duplicate"] == true => Ok(SearchOpen::Duplicate),
        None => Ok(SearchOpen::Current),
        Some(p) if p == "default" => Ok(SearchOpen::Current),
        Some(p) if p == "tab" => Ok(SearchOpen::Duplicate),
        Some(p) if p == "right" => Ok(SearchOpen::split(false)),
        Some(p) if p == "down" => Ok(SearchOpen::split(true)),
        Some(p) if p == "window" => Ok(SearchOpen::WINDOW),
        _ => Err("Invalid bookmark paneType"),
    }
}

impl Desk {
    pub(crate) fn open_mark_item(
        &mut self,
        item: MarkItem,
        open: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if supports(self, &item, open) {
            if let Err(message) = self.place_bookmark(&item, open, w, cx) {
                self.status = message;
            }
            cx.notify();
            return;
        }
        let cmd = match item {
            MarkItem::File(path) => Cmd::Open(path),
            MarkItem::Target(mark) => Cmd::VisitMark(mark),
            MarkItem::Group(_) => Cmd::ManageMark(Action::Fold(item)),
        };
        self.action(cmd, w, cx);
    }

    pub(crate) fn place_bookmark(
        &mut self,
        item: &MarkItem,
        open: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if let MarkItem::File(path) = item
            && !self.v.contains_note(path)
        {
            return match open {
                SearchOpen::Duplicate => self.open_document_tab(path, w, cx),
                SearchOpen::Place(SearchPlace::Split { down }) => {
                    self.quick_file_split(path, down, w, cx)
                }
                SearchOpen::WINDOW if self.tree_window_available(path) => {
                    self.open_quick_file(path, true, w, cx)
                }
                _ => Err(self
                    .appearance
                    .language
                    .text("Файл закладки недоступен", "Bookmark file unavailable")
                    .into()),
            };
        }
        let path = note_path(item)
            .filter(|p| self.v.contains_note(p))
            .ok_or("Заметка закладки недоступна")?;
        let MarkItem::Target(mark) = item else {
            return match open {
                SearchOpen::Duplicate => self.new_note_tab(path.to_owned(), w, cx),
                SearchOpen::Place(place) => self.place_search_result(path, place, None, w, cx),
                _ => Err("Выберите место открытия".into()),
            };
        };
        if self.jump_busy(cx)
            || !self.guard_file_edit(cx)
            || self.review.is_some()
            || self.move_progress.is_some()
            || matches!(open, SearchOpen::Place(_)) && !self.sync(w, cx)
        {
            return Err("Завершите правку перед открытием закладки".into());
        }
        // Resolve against the writer, never against a stale preview or a second disk read.
        let existing = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .find(|t| t.n.path == path);
        let (mut view, range) = if let Some(t) = existing {
            let input = t.e.read(cx);
            if t.opening || input.is_composing() || t.conflict.is_some() {
                return Err("Завершите правку исходной заметки".into());
            }
            let (_, range) = position(mark, &input.value())?;
            let id = t.e.entity_id();
            if open == SearchOpen::Duplicate {
                self.duplicate_range(id, input.committed_text().clone(), range, w, cx);
                return Ok(());
            }
            (
                self.duplicate_view(id, None, cx)
                    .ok_or("Источник заметки недоступен")?,
                range,
            )
        } else {
            let note = self.read_note_for_tab(path)?;
            let (row, range) = position(mark, &note.text)?;
            if open == SearchOpen::Duplicate {
                self.finish_search_jump(
                    path.to_owned(),
                    row,
                    Some(search_navigation::Selection {
                        range,
                        preserve_reading: false,
                    }),
                    Some(PreparedOpen::NewTab(note)),
                    w,
                    cx,
                );
                return Ok(());
            }
            let tab = self.tab(note, w, cx);
            let view = tab.capture_main(cx);
            self.linked_sources.insert(tab.e.entity_id(), tab);
            (view, range)
        };
        let SearchOpen::Place(place) = open else {
            return Err("Выберите место открытия".into());
        };
        view.table_anchor_right = None;
        view.selections = vec![(range.start, range.end, false)];
        view.set_text_anchor(Some((range.start, 0)));
        view.reading = Some(false);
        self.place_note_visit(path, place, vault::Visit::At(Box::new(view)), w, cx)
    }
}

pub(super) fn menu(
    mut menu: PopupMenu,
    desk: &WeakEntity<Desk>,
    source: &mark_edit::Drag,
    window: Option<AnyWindowHandle>,
    lang: vault::UiLanguage,
    panes: &[(&str, SearchOpen)],
) -> PopupMenu {
    for (title, open) in [
        (
            lang.text("Открыть во вкладке", "Open in tab"),
            SearchOpen::Duplicate,
        ),
        (
            lang.text("Открыть справа", "Open to the right"),
            SearchOpen::split(false),
        ),
        (
            lang.text("Открыть снизу", "Open below"),
            SearchOpen::split(true),
        ),
        (
            lang.text("Открыть в новом окне", "Open in new window"),
            SearchOpen::WINDOW,
        ),
    ] {
        if !panes.iter().any(|(_, pane)| *pane == open) {
            continue;
        }
        let source = source.clone();
        let desk = desk.clone();
        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
            let Some(owner) = desk.upgrade() else { return };
            let d = owner.read(cx);
            if !d.valid_mark_drag(&source)
                || d.jump_busy(cx)
                || d.mcp_dialog_open()
                || !supports(d, &source.item, open)
            {
                return;
            }
            let Some(rows) = source.snapshot.upgrade() else {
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
                        p.visit_bookmark(&rows, source.item.clone(), open, w, cx)
                    });
                }
            } else {
                owner.update(cx, |d, cx| {
                    d.open_mark_item(source.item.clone(), open, w, cx)
                });
            }
        }));
    }
    menu.separator()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bookmark_placement_matches_gestures() {
        for (pane, alt, shift) in [
            ("tab", false, false),
            ("right", true, false),
            ("down", true, true),
            ("window", false, true),
        ] {
            let open = request(&json!({"paneType":pane})).unwrap();
            for platform in [true, false] {
                assert!(
                    open == SearchOpen::from_modifiers(Modifiers {
                        control: !platform,
                        platform,
                        alt,
                        shift,
                        ..Default::default()
                    })
                );
            }
        }
        assert!(request(&json!({"duplicate":true})).unwrap() == SearchOpen::Duplicate);
        assert!(request(&json!({"duplicate":false,"paneType":"tab"})).is_err());
        assert!(request(&json!({"paneType":"other"})).is_err());
        assert!(request(&json!({"duplicate":"false"})).is_err());
    }

    #[test]
    fn bookmark_anchor_tracks_duplicate_heading_in_utf8() {
        let mark = Bookmark::Heading {
            path: "a.md".into(),
            trail: vec!["Раздел".into()],
            nested: false,
            occurrence: 1,
        };
        let prefix = "# Раздел\r\nТекст 🌲\r\n";
        let text = format!("{prefix}# Раздел\r\n");
        assert_eq!(
            position(&mark, &text).unwrap(),
            (2, prefix.len()..prefix.len())
        );
        assert!(position(&mark, prefix).is_err());
    }
}
