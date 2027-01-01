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
            pub fn all() -> impl Iterator<Item = Self> {
                Self::ALL.iter().map(|(module, _, _)| *module)
            }
            pub fn import_id(self) -> &'static str {
                match self { $(Self::$kind => $source,)* }
            }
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

impl Workspace {
    /// Profile switches, including the two local services without import IDs.
    pub fn module_switches(
        &self,
    ) -> impl Iterator<Item = (&'static str, Option<&'static str>, bool)> + '_ {
        Module::all()
            .map(|m| (m.setting(), Some(m.import_id()), m.current(self)))
            .chain([
                ("publish", None, self.publish),
                ("pairing", None, self.pairing),
            ])
    }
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
        let source = source.trim_start_matches('\u{feff}');
        let enabled_list = source.trim_start().starts_with('[');
        let mut input = if enabled_list {
            let ids = serde_json::from_str::<Vec<String>>(source)
                .map_err(|_| "Expected an array of enabled module IDs")?;
            if ids.len() > 512 {
                return Err("Expected at most 512 module IDs");
            }
            let mut entries = std::collections::BTreeMap::new();
            for id in ids {
                if id.is_empty()
                    || id.trim() != id
                    || id.chars().any(char::is_control)
                    || entries.insert(id, Value::Bool(true)).is_some()
                {
                    return Err("Expected unique nonempty module IDs");
                }
            }
            entries
        } else {
            serde_json::from_str::<UniqueEntries<Value>>(source)
                .map_err(|_| "Expected core-plugins.json with up to 512 unique fields")?
                .0
        };
        // An unrelated list (e.g. community extensions) cannot propose any
        // changes. An explicit empty list can be reviewed one switch at a time.
        let suggest_disabled = enabled_list
            && (input.is_empty() || Module::ALL.iter().any(|(_, id, _)| input.contains_key(*id)));
        let mut items = Vec::new();
        for &(module, source, setting) in Module::ALL {
            let value = match input.remove(source) {
                Some(value) => value,
                None if suggest_disabled => Value::Bool(false),
                None => continue,
            };
            let before = Change::Module(module, module.current(w));
            let after = value.as_bool().map(|v| Change::Module(module, v));
            // Never disable local recovery through a default bulk selection.
            let selected = after.as_ref().is_some_and(|v| match v {
                Change::Module(m, false) if enabled_list || *m == Module::Recovery => false,
                _ => v != &before,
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
            enabled_list,
            items,
            ignored: input.len(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_list_only_enables_by_default_and_rechecks_before_apply() {
        let mut w = Workspace {
            graph: false,
            canvas: true,
            recovery_enabled: true,
            ..Workspace::default()
        };
        let mut plan =
            Preview::parse_modules(&w, "\u{feff} [\"graph\",\"sync\",\"future\"]").unwrap();
        assert!(plan.enabled_list);
        assert_eq!((plan.ignored, plan.count()), (2, 1));
        plan.apply(&mut w).unwrap();
        assert!(w.graph && w.canvas && w.recovery_enabled);
        plan.items
            .iter_mut()
            .find(|i| i.source == "canvas")
            .unwrap()
            .selected = true;
        assert!(plan.apply(&mut w).is_err());
        assert!(w.canvas);
        let mut plan = Preview::parse_modules(&w, r#"["graph"]"#).unwrap();
        plan.items
            .iter_mut()
            .find(|i| i.source == "canvas")
            .unwrap()
            .selected = true;
        plan.apply(&mut w).unwrap();
        assert!(w.graph && !w.canvas && w.recovery_enabled);
    }

    #[test]
    fn legacy_list_preserves_partial_objects_and_rejects_bad_ids() {
        let w = Workspace::default();
        for src in [
            r#"["graph","graph"]"#,
            r#"["graph",true]"#,
            r#"[""]"#,
            r#"[" graph"]"#,
            r#"{"graph":true,"graph":false}"#,
        ] {
            assert!(Preview::parse_modules(&w, src).is_err());
        }
        let oversized = (0..513).map(|i| format!("id{i}")).collect::<Vec<_>>();
        assert!(Preview::parse_modules(&w, &serde_json::to_string(&oversized).unwrap()).is_err());
        let unknown = Preview::parse_modules(&w, r#"["other-plugin"]"#).unwrap();
        assert!(unknown.items.is_empty());
        assert_eq!(unknown.ignored, 1);
        let empty = Preview::parse_modules(&w, "[]").unwrap();
        assert_eq!(empty.count(), 0);
        assert_eq!(empty.items.len(), Module::ALL.len());
        let partial = Preview::parse_modules(&w, r#"{"graph":false}"#).unwrap();
        assert!(!partial.enabled_list);
        assert_eq!(partial.items.len(), 1);
    }
}
