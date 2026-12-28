use super::*;
use crate::{Cmd, Desk, picker::match_ranges};
use serde_json::{Value, json};
use std::ops::Range;

pub(super) struct Key {
    pub display: String,
    canonical: String,
    pub matched: bool,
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
    pub(super) fn new(d: &Desk, cmd: &Cmd, label: &'a str, input: &str, view: CommandView) -> Self {
        let extension = matches!(cmd, crate::Cmd::Extension(..));
        let pinned = !extension && label.starts_with("★  ");
        let label = if pinned {
            &label["★  ".len()..]
        } else {
            label
        };
        let (title, keys) =
            if extension || matches!(cmd, crate::Cmd::LoadLayout(_)) && label.ends_with('»') {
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
        } else {
            (
                if extension { "extension" } else { "command" },
                None,
                vec![],
            )
        };
        let keys = keys
            .split(" · ")
            .filter(|s| !s.is_empty())
            .enumerate()
            .map(|(i, display)| {
                let canonical = canonical.get(i).map(String::as_str).unwrap_or(display);
                let matched = [display, canonical].iter().any(|key| {
                    filter
                        .key
                        .as_ref()
                        .is_some_and(|k| key.to_lowercase() == *k)
                        || (!q.is_empty() && key.to_lowercase().replace('ё', "е").contains(&q))
                });
                Key {
                    display: display.to_owned(),
                    canonical: canonical.to_owned(),
                    matched,
                }
            })
            .collect::<Vec<_>>();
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
            .map(|k| json!({"display":k.display,"canonical":k.canonical,"matched":k.matched}))
            .collect::<Vec<_>>();
        json!({"kind":self.kind,"id":self.id,"title":self.title,"titleRanges":pairs(&self.title_marks),
        "alternate":self.alternate,"alternateRanges":pairs(&self.alternate_marks),"keys":keys})
    }
}

pub(crate) struct PalettePage<'a> {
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
        let records = (offset..total).take(limit).map(|index| {
            if controls {
                let (label, active, query) = &buttons[index];
                return json!({"index":index,"label":label,"active":active,"query":query,
                    "action":"filter","available":!self.busy});
            }
            let (label, cmd) = &self.rows[index];
            let available =
                !self.busy && !self.stale && !matches!(cmd, Cmd::Folder | Cmd::Extension(..));
            let pinned = if available {
                d.command_pin_state(cmd)
            } else {
                None
            };
            let caption = Caption::new(d, cmd, label, self.query, self.view);
            json!({"index":index,"label":label,"available":available,"pinned":pinned,
                "command":caption.describe()})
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
            "commandPicker":true,"slash":self.slash,"stale":self.stale,"literalSuffixes":suffixes,
            "buttonCount":buttons.len(),"section":if controls{"buttons"}else{"rows"},
            "selected":(self.selected<self.rows.len()).then_some(self.selected),
            "query":self.query,"token":self.token,"pending":self.busy,"error":self.error,"canCreate":false,
            "linkChoice":false,"graphSourceChoice":false,"rows":rows,"total":total,"nextOffset":next
        }))
    }
}
