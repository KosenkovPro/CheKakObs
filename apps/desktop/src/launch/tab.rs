use super::*;
use vault::launch::TabRequest;

impl Desk {
    pub(super) fn launch_tab(
        &mut self,
        tab: TabRequest,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        let busy = lang.text(
            "Завершите ввод и дождитесь открытия окон",
            "Finish editing and wait for windows to open",
        );
        if tab_search::Views::guard_tabs(self, cx).is_err() || self.group_input_pending(cx) {
            return Err(busy.into());
        }
        // Validate the literal path before changing focus. Do not interpret a
        // hash in a filename as a heading or retry a missing path by basename.
        let kind = if let Some(path) = &tab.file {
            let kind = self
                .v
                .document_kind_at(path)
                .ok_or_else(|| lang.text("Документ не найден", "Document not found"))?;
            tab.check_kind(kind)?;
            Some(kind)
        } else {
            None
        };
        let local = tab.view.as_deref() == Some("localgraph");
        let graph = local || tab.view.as_deref() == Some("graph");
        if graph && !self.workspace.graph {
            return Err(lang.text("Граф выключен", "Graph disabled").into());
        }
        if let Some(position) = tab.group {
            let groups = self.graph_groups();
            let missing = lang.text(
                "Группа недоступна. Обновите список вкладок",
                "Group unavailable. Refresh the tab list",
            );
            let group = groups
                .get(position.checked_sub(1).ok_or(missing)?)
                .ok_or(missing)?;
            if !std::sync::Arc::ptr_eq(group, &self.main_links[0].group) {
                self.select_group_for_zoom(group, false, w, cx)
                    .map_err(|_| missing)?;
            }
        }
        if graph {
            let anchor = if local {
                let current = tab
                    .file
                    .or_else(|| self.selected_link(false).map(|l| l.path(self).to_owned()))
                    .or_else(|| self.tabs.get(self.active).map(|t| t.n.path.clone()))
                    .filter(|p| self.v.contains_note(p))
                    .ok_or_else(|| {
                        lang.text(
                            "Укажите заметку для локального графа",
                            "Specify a note for the local graph",
                        )
                    })?;
                Some(current)
            } else {
                None
            };
            if !self.guard_file_edit(cx) || !self.sync(w, cx) {
                return Err(busy.into());
            }
            self.open_graph_tab(vault::GraphState::initial(anchor, false), w, cx);
        } else if let Some(path) = tab.file {
            if kind == Some("markdown") {
                return self.new_note_tab(path, w, cx);
            }
            return self.document_tab_at(path, "", w, cx);
        } else {
            self.action(Cmd::NewTab, w, cx);
        }
        Ok(())
    }
}
