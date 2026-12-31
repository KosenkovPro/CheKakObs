use super::*;
use crate::{Cmd, Desk, picker::match_ranges};
use serde_json::{Value, json};
use std::ops::Range;

pub(super) struct Key {
    pub display: String,
    canonical: String,
    pub matched: bool,
    pub conflict: bool,
    binding_index: usize,
    exact: bool,
}
pub(super) struct Caption<'a> {
    pub pinned: bool,
    pub title: &'a str,
    pub title_marks: Vec<Range<usize>>,
    pub alternate: String,
    pub alternate_marks: Vec<Range<usize>>,
    pub keys: Vec<Key>,
    id: Option<String>,
    kind: &'static str,
}

impl<'a> Caption<'a> {
    pub(super) fn new(
        d: &Desk,
        cmd: &Cmd,
        label: &'a str,
        input: &str,
        view: CommandView,
        conflicts: &std::collections::BTreeSet<&str>,
    ) -> Self {
        let package = match cmd {
            Cmd::Extension(id, c) => Some(crate::extensions::command_id(id, c)),
            _ => None,
        };
        let pinned = label.starts_with("★  ")
            && package
                .as_ref()
                .is_none_or(|id| d.workspace.pinned_commands.contains(id));
        let label = if pinned {
            &label["★  ".len()..]
        } else {
            label
        };
        let (title, keys) = if package
            .as_ref()
            .is_some_and(|id| !d.workspace.hotkeys.contains_key(id))
            || matches!(cmd, crate::Cmd::LoadLayout(_)) && label.ends_with('»')
        {
            (label, "")
        } else {
            label.rsplit_once("   ").unwrap_or((label, ""))
        };

        let filter = CommandQuery::parse(input);
        let q = filter.normalized();
        let lang = d.appearance.language;
        let mut alternatives = Vec::new();
        let (kind, id, canonical) = if let Cmd::LoadLayout(name) = cmd {
            if !q.is_empty() {
                for prefix in ["Workspaces", "Рабочие пространства", "Раскладка"]
                {
                    alternatives.push(format!("{prefix} {name}"));
                }
            }
            (
                "layout",
                Some(super::super::layout_command_id(&d.layouts, name)),
                d.layouts.shortcuts.get(name).cloned().unwrap_or_default(),
            )
        } else if let Some(c) = Command::lookup(cmd) {
            if !q.is_empty() {
                alternatives.extend(
                    [
                        c.view_title(lang.other(), view),
                        c.title_in(lang),
                        c.title_in(lang.other()),
                    ]
                    .map(str::to_owned),
                );
            }
            (
                "command",
                Some(c.id.to_owned()),
                c.keys(&d.workspace)
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            )
        } else if let Some(id) = package {
            let keys = d.workspace.hotkeys.get(&id).cloned().unwrap_or_default();
            ("extension", Some(id), keys)
        } else {
            ("command", None, vec![])
        };
        let mut keys = keys
            .split(" · ")
            .filter(|s| !s.is_empty())
            .enumerate()
            .map(|(i, display)| {
                let canonical = canonical.get(i).map(String::as_str).unwrap_or(display);
                let exact = filter.key.as_ref().is_some_and(|wanted| {
                    [display, canonical]
                        .iter()
                        .any(|key| key.to_lowercase() == *wanted)
                });
                let matched = exact
                    || (!q.is_empty()
                        && [display, canonical]
                            .iter()
                            .any(|key| key.to_lowercase().replace('ё', "е").contains(&q)));
                Key {
                    display: display.to_owned(),
                    canonical: canonical.to_owned(),
                    conflict: conflicts.contains(canonical),
                    binding_index: i,
                    exact,
                    matched,
                }
            })
            .collect::<Vec<_>>();
        // Preserve the saved order within each group. A narrow row should show
        // the requested shortcut even if it is the last one in the binding.
        keys.sort_by_key(|key| {
            (
                !key.exact,
                filter.flags[5] && !key.conflict,
                !key.matched,
                !key.conflict,
            )
        });
        let title_marks = match_ranges(title, &q);
        let (alternate, alternate_marks) = if let Some(id) = id.as_ref().filter(|id| {
            filter.has_id()
                || (!q.is_empty()
                    && id.contains(&q)
                    && (id.as_str() == q || title_marks.is_empty()))
        }) {
            (
                id.clone(),
                match_ranges(id, if filter.has_id() { id } else { &q }),
            )
        } else if title_marks.is_empty() {
            alternatives
                .into_iter()
                .find_map(|s| {
                    let marks = match_ranges(&s, &q);
                    (!marks.is_empty()).then_some((s, marks))
                })
                .unwrap_or_default()
        } else {
            Default::default()
        };
        Self {
            pinned,
            title,
            title_marks,
            alternate,
            alternate_marks,
            keys,
            id,
            kind,
        }
    }
    fn describe(&self) -> Value {
        let pairs =
            |ranges: &[Range<usize>]| ranges.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>();
        let keys = self
            .keys
            .iter()
            .map(|k| json!({"display":k.display,"canonical":k.canonical,"matched":k.matched,"conflict":k.conflict,"bindingIndex":k.binding_index}))
            .collect::<Vec<_>>();
        json!({"kind":self.kind,"id":self.id,"title":self.title,"titleRanges":pairs(&self.title_marks),
        "alternate":self.alternate,"alternateRanges":pairs(&self.alternate_marks),"keys":keys})
    }
}

pub(crate) struct PalettePage<'a> {
    pub viewport: crate::hotkeys::PickerViewport<'a>,
    pub query: &'a str,
    pub rows: &'a [(String, Cmd)],
    pub selected: usize,
    pub busy: bool,
    pub stale: bool,
    pub error: &'a str,
    pub token: &'a str,
    pub slash: bool,
    pub view: CommandView,
}
impl PalettePage<'_> {
    pub fn read(self, d: &Desk, args: &Value) -> chekakobs_mcp::Reply {
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let limit = args["limit"].as_u64().unwrap_or(25) as usize;
        let controls = args["section"] == "buttons";
        if (args.get("token").is_some()
            || args.get("itemOffset").is_some()
            || controls && offset != 0)
            && args["token"] != self.token
        {
            return Err("Refresh desktop_picker before continuing");
        }
        let buttons = if self.slash {
            vec![]
        } else {
            CommandQuery::parse(self.query).controls(d.appearance.language)
        };
        let total = if controls {
            buttons.len()
        } else {
            self.rows.len()
        };
        if offset > total {
            return Err("Invalid palette offset");
        }
        let conflicts = crate::hotkeys::conflicts(&d.workspace, &d.layouts);
        let records = (offset..total).take(limit).map(|index| {
            if controls {
                let (label, active, query) = &buttons[index];
                return json!({"index":index,"label":label,"active":active,"query":query,
                    "action":"filter","available":!self.busy});
            }
            let (label, cmd) = &self.rows[index];
            let available =
                !self.busy && !self.stale && !matches!(cmd, Cmd::Folder | Cmd::Extension(..));
            let pinned =
                if available || (!self.busy && !self.stale && matches!(cmd, Cmd::Extension(..))) {
                    d.command_pin_state(cmd)
                } else {
                    None
                };
            let caption = Caption::new(d, cmd, label, self.query, self.view, &conflicts);
            let mut command = caption.describe();
            if let Cmd::Extension(_, definition) = cmd {
                command["builtin"] = json!(definition.action);
            }
            json!({"index":index,"label":label,"available":available,"pinned":pinned,
                "canConfigureHotkey":pinned.is_some() && !d.preferences_pending,"command":command})
        });
        let (rows, next) = crate::mcp_session::record_page(args, offset, total, records)?;
        let suffixes: &[&str] = if !self.slash || self.busy || self.stale {
            &[]
        } else if self.rows.is_empty() {
            &["space", "slash", "newline"]
        } else {
            &["space", "slash"]
        };
        Ok(json!({
            "viewport":self.viewport.describe(),
            "commandPicker":true,"slash":self.slash,"stale":self.stale,"literalSuffixes":suffixes,
            "buttonCount":buttons.len(),"section":if controls{"buttons"}else{"rows"},
            "selected":(self.selected<self.rows.len()).then_some(self.selected),
            "query":self.query,"token":self.token,"pending":self.busy,"error":self.error,"canCreate":false,
            "linkChoice":false,"graphSourceChoice":false,"rows":rows,"total":total,"nextOffset":next
        }))
    }
}
