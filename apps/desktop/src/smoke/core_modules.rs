use super::{Cmd, Desk, Window, scripted_key};
use crate::settings::Setting::*;
use gpui::Context;
use std::{fs, path::Path};

pub(super) const TICKS: usize = 14 + super::module_clicks::TICKS;
#[derive(Default)]
pub(super) struct Check(usize, super::module_clicks::Check);

fn palette(s: &Desk) -> usize {
    s.commands("")
        .into_iter()
        .filter(|(_, c)| matches!(c, Cmd::Quick | Cmd::Layouts | Cmd::Graph(_)))
        .count()
}
impl Check {
    pub(super) fn step(
        &mut self,
        root: &Path,
        s: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        if self.0 == 14 {
            return self.1.step(root, s, w, cx);
        }
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        let dir = root.join("core-modules");
        let name = "Проверка.md";
        let note = dir.join(name);
        let body = "\u{feff}---\r\nключ: '01'\r\n---\r\n# Проверка 🧭\r\n";
        match self.0 {
            0 => {
                fs::create_dir(&dir).unwrap();
                fs::write(&note, body).unwrap();
                s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
                s.apply_layout(Default::default(), w, cx);
                s.edit_note(name.into(), w, cx);
                assert_eq!(palette(s), 4);
                s.action(Cmd::Quick, w, cx);
            }
            1 => {
                assert!(s.picker.is_some());
                s.change_setting(QuickSwitcher, w, cx).unwrap();
                assert!(s.picker.is_none());
                s.action(Cmd::Layouts, w, cx);
            }
            2 => {
                assert!(s.manager.is_some());
                s.change_setting(Workspaces, w, cx).unwrap();
                assert!(s.manager.is_none());
                s.action(Cmd::Graph(true), w, cx);
            }
            3 => {
                let state = s.graph.as_ref().unwrap().state(true, cx);
                s.change_setting(GraphView, w, cx).unwrap();
                assert_eq!(palette(s), 0);
                for cmd in [
                    Cmd::Quick,
                    Cmd::Layouts,
                    Cmd::Graph(false),
                    Cmd::Graph(true),
                    Cmd::ResumeGraph,
                ] {
                    assert!(!s.enabled(&cmd));
                    s.action(cmd, w, cx);
                }
                assert!(
                    s.graph.is_none()
                        && s.graph_tab.is_none()
                        && s.manager.is_none()
                        && s.picker.is_none()
                );
                s.apply_layout(
                    vault::Layout {
                        graph: Some(state),
                        ..Default::default()
                    },
                    w,
                    cx,
                );
                assert!(s.graph.is_none() && s.graph_tab.is_none());
                s.edit_note(name.into(), w, cx);
                w.on_next_frame(|w, cx| {
                    scripted_key("ctrl-o", w, cx);
                    scripted_key("ctrl-g", w, cx)
                });
            }
            4 => {
                assert!(s.graph.is_none() && s.picker.is_none());
                assert_eq!(s.v.workspace().unwrap(), s.workspace);
                for setting in [QuickSwitcher, Workspaces, GraphView] {
                    s.change_setting(setting, w, cx).unwrap();
                }
                assert_eq!(palette(s), 4);
                w.on_next_frame(|w, cx| scripted_key("ctrl-o", w, cx));
            }
            5 => {
                assert!(s.picker.is_some());
                w.on_next_frame(|w, cx| scripted_key("escape", w, cx));
            }
            6 => {
                assert!(s.picker.is_none());
                w.on_next_frame(|w, cx| scripted_key("ctrl-g", w, cx));
            }
            7 => {
                assert!(s.graph.is_some());
                s.leave_graph();
                assert!(s.graph_tab.is_some());
                s.action(Cmd::Unlinked, w, cx);
                assert!(s.backlinks.is_some());
                s.change_setting(BackLinks, w, cx).unwrap();
                assert!(
                    s.backlinks.is_none()
                        && !s.enabled(&Cmd::Backlinks)
                        && !s.enabled(&Cmd::Unlinked)
                );
                s.action(Cmd::Outgoing, w, cx);
                assert!(s.sidebar.outgoing);
                s.change_setting(OutgoingLinks, w, cx).unwrap();
                s.action(Cmd::Backlinks, w, cx);
                s.action(Cmd::Outgoing, w, cx);
                assert!(!s.sidebar.outgoing && s.backlinks.is_none() && !s.enabled(&Cmd::PinLinks));
                s.change_setting(OutgoingLinks, w, cx).unwrap();
                s.change_setting(BackLinks, w, cx).unwrap();
                let before = s.workspace.clone();
                for setting in [
                    Recovery,
                    FilesView,
                    VaultSearch,
                    QuickSwitcher,
                    Workspaces,
                    GraphView,
                    BackLinks,
                    OutgoingLinks,
                    Bookmarks,
                    RandomNote,
                    Outline,
                    Tags,
                    PagePreview,
                    Properties,
                    Footnotes,
                    Daily,
                    Templates,
                    Composer,
                    UniqueNote,
                    Palette,
                    Slash,
                    Words,
                    Bases,
                    Canvas,
                    Web,
                    Slides,
                    Recorder,
                    Publish,
                    Pair,
                ] {
                    s.change_setting(setting.clone(), w, cx).unwrap();
                    assert_ne!(s.workspace, before);
                    assert_eq!(s.v.workspace().unwrap(), s.workspace);
                    s.change_setting(setting, w, cx).unwrap();
                    assert_eq!(s.workspace, before);
                }
                assert!(s.graph_tab.is_none());
                assert_eq!(s.v.workspace().unwrap(), before);
                s.action(
                    Cmd::VisitMark(vault::Bookmark::Search {
                        term: "Проверка".into(),
                        case_sensitive: true,
                    }),
                    w,
                    cx,
                );
                assert_eq!(s.term, "Проверка");
                s.change_setting(FilesView, w, cx).unwrap();
                assert!(!s.enabled(&Cmd::RevealTree) && !s.enabled(&Cmd::FilesPane));
                assert!(s.save_session(w, cx));
                s.change_setting(VaultSearch, w, cx).unwrap();
            }
            8 => {
                assert!(
                    s.bookmarks && s.term.is_empty() && s.results.is_none() && s.paths.is_empty()
                );
                assert_eq!(s.parked_query.as_deref(), Some("Проверка"));
                s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
                assert!(s.bookmarks && !s.workspace.files_enabled && !s.workspace.search_enabled);
                assert_eq!(s.parked_query.as_deref(), Some("Проверка"));
                for cmd in [
                    Cmd::Search,
                    Cmd::SearchPane,
                    Cmd::FilesPane,
                    Cmd::RevealTree,
                    Cmd::VisitMark(vault::Bookmark::Folder("Дерево/".into())),
                    Cmd::VisitMark(vault::Bookmark::Search {
                        term: "Другой".into(),
                        case_sensitive: false,
                    }),
                ] {
                    assert!(!s.enabled(&cmd));
                    s.action(cmd, w, cx);
                }
                s.select_tag("другой", false, w, cx);
                s.change_setting(Bookmarks, w, cx).unwrap();
                w.on_next_frame(|w, cx| scripted_key("ctrl-shift-f", w, cx));
            }
            9 => {
                assert!(
                    !s.bookmarks
                        && s.q.read(cx).value().is_empty()
                        && s.paths.is_empty()
                        && s.results.is_none()
                );
                assert_eq!(s.parked_query.as_deref(), Some("Проверка"));
                assert!(s.save_session(w, cx));
                s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
                assert_eq!(s.parked_query.as_deref(), Some("Проверка"));
                s.change_setting(Bookmarks, w, cx).unwrap();
                s.change_setting(VaultSearch, w, cx).unwrap();
                w.on_next_frame(|w, cx| scripted_key("ctrl-shift-f", w, cx));
            }
            10 => {
                assert_eq!(s.q.read(cx).value().as_ref(), "Проверка");
                assert!(s.search_open && !s.bookmarks && s.case_sensitive);
                if s.results.is_none() {
                    return false;
                }
                assert_eq!(s.results.as_ref().unwrap().files, 1);
                s.action(Cmd::Clear, w, cx);
            }
            11 => {
                assert!(s.term.is_empty() && s.paths.is_empty());
                s.select_tag("тест", false, w, cx);
                assert_eq!(s.term, "tag:#тест");
                s.change_setting(FilesView, w, cx).unwrap();
                s.action(Cmd::FilesPane, w, cx);
            }
            12 => {
                if s.paths.is_empty() {
                    return false;
                }
                assert_eq!(s.paths[0], name);
                assert_eq!(s.parked_query.as_deref(), Some("tag:#тест"));
                s.change_setting(VaultSearch, w, cx).unwrap();
                s.action(Cmd::SearchPane, w, cx);
                assert!(s.term.is_empty() && !s.search_open);
                s.change_setting(VaultSearch, w, cx).unwrap();
            }
            13 => {
                assert!(s.workspace.files_enabled && s.workspace.search_enabled);
                assert_eq!(s.v.workspace().unwrap(), s.workspace);
                s.action(Cmd::History, w, cx);
                assert!(s.history.is_some());
                s.change_setting(Recovery, w, cx).unwrap();
                assert!(
                    !s.enabled(&Cmd::History) && s.enabled(&Cmd::Drafts) && s.enabled(&Cmd::Trash)
                );
                s.action(Cmd::History, w, cx);
                assert!(s.history.is_none() && s.sidebar.history_request.is_none());
                s.change_setting(Recovery, w, cx).unwrap();
                assert!(s.enabled(&Cmd::History));
                assert_eq!(fs::read(&note).unwrap(), body.as_bytes());
                assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
                eprintln!(
                    "Core modules: 29 settings, recovery, files, search, session, quick switcher, layouts, graph, unchanged vault"
                );
            }
            _ => unreachable!(),
        }
        self.0 += 1;
        false
    }
}
