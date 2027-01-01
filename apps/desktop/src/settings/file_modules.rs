//! Review the open files affected by turning off Canvas or Bases. Never
//! serialize document paths, cell values or card text in settings snapshots.
use super::*;
use std::collections::BTreeSet;
use vault::editor_import::Module;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Canvas,
    Bases,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Impact {
    pub kind: Kind,
    files: usize,
    detached: usize,
    opening: usize,
    stamp: String,
}

impl Kind {
    pub(super) fn module(self) -> Module {
        match self {
            Self::Canvas => Module::Canvas,
            Self::Bases => Module::Bases,
        }
    }

    fn accepts(self, path: &str) -> bool {
        let suffix = match self {
            Self::Canvas => "canvas",
            Self::Bases => "base",
        };
        path.rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case(suffix))
    }

    fn pending(self, d: &Desk, cx: &App) -> usize {
        let editing = |desk: &Desk| match self {
            Self::Canvas => desk.pending_canvas_path(cx).is_some(),
            Self::Bases => desk.pending_base_path().is_some(),
        };
        let windows = d
            .files_out
            .iter()
            .filter(|(path, link)| self.accepts(path) && editing(link.view.read(cx)))
            .count();
        let embeds = match self {
            Self::Bases => d.pending_embedded_bases().count(),
            Self::Canvas => 0,
        };
        windows + embeds + usize::from(editing(d))
    }

    pub(super) fn capture(self, d: &Desk) -> Impact {
        let mut files = BTreeSet::new();
        for (path, _) in d.file_items() {
            if self.accepts(path) {
                files.insert(path);
            }
        }
        let mut groups = Vec::new();
        for pane in d.split.iter().chain(d.grid.branches.iter().map(|(_, p)| p)) {
            for (path, _) in &pane.state.file_slots {
                if self.accepts(path) {
                    files.insert(path);
                    groups.push((pane.mirror.entity_id(), path));
                }
            }
        }
        let mut hosts = Vec::new();
        for (path, link) in d.files_out.iter() {
            if self.accepts(path) {
                files.insert(path);
                hosts.push((path, link.window.window_id()));
            }
        }
        let mut opening = Vec::new();
        for (path, tasks) in d.file_openings.iter() {
            if self.accepts(path) {
                files.insert(path);
                opening.extend(
                    tasks
                        .iter()
                        .map(|(_, task)| (path, std::rc::Rc::as_ptr(task))),
                );
            }
        }
        Impact {
            kind: self,
            files: files.len(),
            detached: hosts.len(),
            opening: opening.len(),
            stamp: crate::mcp_session::digest_hex(&format!(
                "{files:?}/{groups:?}/{hosts:?}/{opening:?}"
            )),
        }
    }

    pub(super) fn description(self, d: &Desk, cx: &App, default: &'static str) -> String {
        let lang = d.appearance.language;
        let pending = self.pending(d, cx);
        if pending > 0 {
            return format!(
                "{} · {pending}",
                lang.text(
                    "Перед отключением завершите или отмените правки",
                    "Finish or cancel edits before disabling",
                )
            );
        }
        self.capture(d)
            .notice(lang)
            .unwrap_or_else(|| default.to_string())
    }

    pub(crate) fn report(self, d: &Desk, cx: &App) -> serde_json::Value {
        let mut info = self.capture(d).record();
        info["pendingEdits"] = self.pending(d, cx).into();
        info
    }
}

impl Impact {
    pub(super) fn notice(&self, lang: vault::UiLanguage) -> Option<String> {
        (self.files > 0).then(|| {
            format!(
                "{} · {} {} · {} {} · {} {}",
                crate::command_modules::module_title(self.kind.module(), lang),
                lang.text("При отключении закроются документы", "Documents to close"),
                self.files,
                lang.text("Отдельные окна", "Detached windows"),
                self.detached,
                lang.text("Открываются", "Opening"),
                self.opening
            )
        })
    }

    pub(super) fn record(&self) -> serde_json::Value {
        serde_json::json!({"module": self.kind.module().setting(), "documents": self.files,
            "detached": self.detached, "opening": self.opening})
    }
}
