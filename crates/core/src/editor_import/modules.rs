//! Map only built-in workspace switches. No plugin discovery or file access.
use super::{Change, Item, Preview, Workspace};
use crate::shortcut_import::UniqueEntries;
use serde_json::Value;

macro_rules! modules {
    ($($kind:ident, $source:literal, $setting:literal, $($field:ident).+;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Module { $($kind,)* }

        impl Module {
            const ALL: &'static [(Self, &'static str, &'static str)] = &[
                $((Self::$kind, $source, $setting),)*
            ];
            pub fn setting(self) -> &'static str {
                match self { $(Self::$kind => $setting,)* }
            }
            pub fn current(self, w: &Workspace) -> bool {
                match self { $(Self::$kind => w.$($field).+,)* }
            }
            pub(super) fn set(self, w: &mut Workspace, enabled: bool) {
                match self { $(Self::$kind => w.$($field).+ = enabled,)* }
            }
        }
    };
}

modules! {
    Files, "file-explorer", "files", files_enabled;
    Search, "global-search", "search", search_enabled;
    Quick, "switcher", "quickSwitcher", quick_switcher;
    Graph, "graph", "graph", graph;
    Backlinks, "backlink", "backlinks", backlinks;
    Canvas, "canvas", "canvas", canvas;
    Outgoing, "outgoing-link", "outgoing", outgoing;
    Tags, "tag-pane", "tags", tags;
    Properties, "properties", "properties", properties;
    Preview, "page-preview", "pagePreview", page_preview;
    Daily, "daily-notes", "daily", journal.daily;
    Templates, "templates", "templates", journal.templates;
    Composer, "note-composer", "composer", composer;
    Palette, "command-palette", "palette", palette;
    Slash, "slash-command", "slash", slash;
    Bookmarks, "bookmarks", "bookmarks", bookmarks_enabled;
    Unique, "zk-prefixer", "uniqueNote", journal.unique;
    Random, "random-note", "randomNote", journal.random;
    Outline, "outline", "outline", outline;
    Words, "word-count", "wordCount", words;
    Slides, "slides", "slides", slides;
    Recorder, "audio-recorder", "recorder", recorder;
    Workspaces, "workspaces", "workspaces", workspaces;
    Recovery, "file-recovery", "recovery", recovery_enabled;
    Web, "webviewer", "web", web;
    Footnotes, "footnotes", "footnotes", footnotes;
    Bases, "bases", "bases", bases;
}

impl Module {
    pub(super) fn fields(
        w: &Workspace,
    ) -> impl Iterator<Item = (&'static str, &'static str, Change)> + '_ {
        Self::ALL.iter().map(|&(module, source, setting)| {
            (source, setting, Change::Module(module, module.current(w)))
        })
    }
}

impl Preview {
    pub fn parse_modules(w: &Workspace, source: &str) -> Result<Self, &'static str> {
        if source.len() > 65536 {
            return Err("core-plugins.json exceeds 64 KiB");
        }
        let UniqueEntries(mut input) =
            serde_json::from_str::<UniqueEntries<Value>>(source.trim_start_matches('\u{feff}'))
                .map_err(|_| "Expected core-plugins.json with up to 512 unique fields")?;
        let mut items = Vec::new();
        for &(module, source, setting) in Module::ALL {
            let Some(value) = input.remove(source) else {
                continue;
            };
            let before = Change::Module(module, module.current(w));
            let after = value.as_bool().map(|v| Change::Module(module, v));
            // Never disable local recovery through a default bulk selection.
            let selected = after.as_ref().is_some_and(|v| {
                v != &before && !matches!(v, Change::Module(Module::Recovery, false))
            });
            items.push(Item {
                source,
                setting,
                before,
                after,
                selected,
            });
        }
        Ok(Self {
            items,
            ignored: input.len(),
        })
    }
}
