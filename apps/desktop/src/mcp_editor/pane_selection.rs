use super::*;

pub(super) fn command(id: &str) -> Option<Cmd> {
    let cmd = hotkeys::COMMANDS
        .iter()
        .find(|entry| entry.id == id)?
        .action();
    editor_menu::pane_selection(&cmd).then_some(cmd)
}

pub(super) fn menu(lang: vault::UiLanguage) -> Value {
    Value::Array(
        editor_menu::linked_groups(lang, true)
            .filter_map(|(title, ids)| {
                let ids = ids
                    .iter()
                    .copied()
                    .filter(|id| command(id).is_some())
                    .collect::<Vec<_>>();
                (!ids.is_empty()).then(|| json!({"title":title,"ids":ids}))
            })
            .collect(),
    )
}

impl Desk {
    pub(super) fn pane_selection_command(
        &self,
        tab: &Tab,
        editor: &Entity<EditorState>,
        target: PaneTarget,
        args: &Value,
        w: &mut Window,
        cx: &mut App,
    ) -> Reply {
        let cmd = args["id"]
            .as_str()
            .and_then(command)
            .ok_or("Choose a selection command from desktop_editor.menu")?;
        let lang = self.appearance.language;
        let field = editor.read(cx);
        match &cmd {
            Cmd::InlineJump(action) => {
                let destination = tab
                    .live
                    .inline_destination(tab.e.read(cx), field, *action)
                    .map_err(|_| "No matching link or tag. Check the selection")?;
                editor_menu::show_inline_target(editor, *action, destination, false, lang, w, cx);
            }
            Cmd::VisitFootnote => {
                if field.selection_summary().0 != 1 {
                    return Err("Select a single footnote marker or body");
                }
                if let Some(pane) = target.pane(self).filter(|pane| pane.mirror == *editor) {
                    let source = tab.e.entity_id();
                    let revision = tab.e.read(cx).editor_history().0;
                    let previous = pane
                        .last_reference
                        .get()
                        .filter(|(id, rev, _)| *id == source && *rev == revision)
                        .map(|(_, _, at)| at);
                    let (range, marker) = tab
                        .reference_target(field.selected_range(), previous, cx)
                        .map_err(|_| "Check the footnote or wait for editor links to refresh")?;
                    if let Some(at) = marker {
                        pane.last_reference.set(Some((source, revision, at)));
                    }
                    editor.update(cx, |state, cx| {
                        groups::reveal_selections(state, std::iter::once(&range), cx);
                        state.set_selected_range(range, cx);
                    });
                    w.refresh();
                } else {
                    let link = self
                        .pane_link(target)
                        .filter(|link| link.editor().as_ref() == Some(editor))
                        .ok_or("Linked editor unavailable")?;
                    link.visit_reference(tab, editor, false, w, cx)
                        .map_err(|_| "Check the footnote or wait for editor links to refresh")?;
                }
            }
            _ => {
                editor_menu::run_readonly(editor, &cmd, false, lang, w, cx)
                    .map_err(|_| "No matching target or selection step. Refresh desktop_editor")?;
            }
        }
        let mut reply = json!({"dispatched":true,"id":args["id"],"textChanged":false});
        command_snapshot(&mut reply, editor.read(cx), args);
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn background_menu_matches_dispatch_in_both_languages() {
        let expected = hotkeys::COMMANDS
            .iter()
            .filter(|entry| editor_menu::pane_selection(&entry.action()))
            .map(|entry| entry.id)
            .collect::<BTreeSet<_>>();
        for lang in [vault::UiLanguage::Ru, vault::UiLanguage::En] {
            let groups = menu(lang);
            let mut ids = BTreeSet::new();
            for group in groups.as_array().unwrap() {
                let items = group["ids"].as_array().unwrap();
                assert!(!items.is_empty());
                for item in items {
                    let id = item.as_str().unwrap();
                    assert!(ids.insert(id), "{id}");
                    assert!(command(id).is_some(), "{id}");
                }
            }
            assert_eq!(ids, expected);
        }
        for id in [
            "visit-footnote",
            "task-next-open",
            "heading-parent",
            "select-code-block",
            "select-all-occurrences",
            "expand-brackets",
            "tag-previous",
            "undo-selection",
        ] {
            assert!(command(id).is_some(), "{id}");
        }
        for id in [
            "task-complete",
            "section-move-up",
            "copy-selection",
            "find-in-body",
            "cut-selection",
            "paste-plain",
            "section-copy",
            "unknown",
        ] {
            assert!(command(id).is_none(), "{id}");
        }
    }
}
