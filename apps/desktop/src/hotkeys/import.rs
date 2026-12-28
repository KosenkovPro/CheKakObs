use super::*;
use std::collections::{BTreeMap, BTreeSet};
use vault::shortcut_import::{Entry, Shortcut};

fn target(id: &str) -> Option<Command> {
    let id = match id {
        "app:go-back" => "back",
        "app:go-forward" => "forward",
        "app:open-settings" => "settings",
        "app:toggle-left-sidebar" => "left",
        "app:toggle-right-sidebar" => "right",
        "app:go-to-last-tab" => "tab-last",
        "workspace:new-tab" => "new-tab",
        "workspace:close" => "close",
        "workspace:close-others" => "close-others",
        "workspace:next-tab" => "next-tab",
        "workspace:previous-tab" => "prev-tab",
        "workspace:toggle-pin" => "pin",
        "workspace:toggle-stacked-tabs" => "stack-tabs",
        "workspace:split-vertical" => "split-right",
        "workspace:split-horizontal" => "split-down",
        "workspace:undo-close-pane" => "reopen",
        "editor:save-file" => "save",
        "editor:open-search" => "find-in-note",
        "editor:open-search-replace" => "replace-in-note",
        "editor:toggle-source" => "read",
        "editor:toggle-fold" => "toggle-fold",
        "editor:fold-more" => "fold-more",
        "editor:fold-less" => "fold-less",
        "editor:fold-all" => "collapse-reading",
        "editor:unfold-all" => "expand-reading",
        "editor:toggle-bold" => "bold",
        "editor:toggle-italics" => "italic",
        "editor:toggle-strikethrough" => "strike",
        "editor:toggle-highlight" => "highlight",
        "editor:toggle-code" => "inline-code",
        "editor:toggle-blockquote" => "quote",
        "editor:toggle-comments" => "toggle-comment",
        "editor:toggle-bullet-list" => "bullet-list",
        "editor:toggle-numbered-list" => "numbered-list",
        "editor:toggle-checklist-status" => "task",
        "editor:insert-callout" => "insert-callout",
        "editor:insert-codeblock" => "toggle-code-block",
        "editor:insert-mathblock" => "insert-display-math",
        "editor:insert-table" => "table-insert",
        "editor:indent-list" => "list-indent",
        "editor:unindent-list" => "list-outdent",
        "editor:swap-line-up" => "raw-line-up",
        "editor:swap-line-down" => "raw-line-down",
        "editor:add-cursor-above" => "cursor-above",
        "editor:add-cursor-below" => "cursor-below",
        "file-explorer:new-file" => "new",
        "file-explorer:new-folder" => "new-folder",
        "file-explorer:reveal-active-file" => "reveal-tree",
        "global-search:open" => "search",
        "switcher:open" => "quick",
        "graph:open" => "graph",
        "graph:open-local" => "local-graph",
        "daily-notes" => "today",
        "daily-notes:goto-prev" => "previous-day",
        "daily-notes:goto-next" => "next-day",
        "outline:open" => "outline",
        "command-palette:open" => "palette",
        _ => {
            let digit = id.strip_prefix("app:go-to-tab-")?;
            if !matches!(digit, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8") {
                return None;
            }
            return COMMANDS
                .iter()
                .find(|c| c.id.strip_prefix("tab-") == Some(digit))
                .copied();
        }
    };
    COMMANDS.iter().find(|cmd| cmd.id == id).copied()
}

fn key(k: &Shortcut) -> Result<String, &'static str> {
    let mut m = gpui::Modifiers::default();
    for modifier in &k.modifiers {
        let flag = match modifier.as_str() {
            "Mod" => &mut m.control,
            "Ctrl" if !cfg!(target_os = "macos") => &mut m.control,
            "Alt" => &mut m.alt,
            "Shift" => &mut m.shift,
            _ => return Err("unsupported"),
        };
        if *flag {
            return Err("unsupported");
        }
        *flag = true;
    }
    let raw = match k.key.as_str() {
        "ArrowLeft" => "left",
        "ArrowRight" => "right",
        "ArrowUp" => "up",
        "ArrowDown" => "down",
        other => other,
    };
    let chord = named_chord(raw, m)
        .filter(|s| parse_chord(s).is_some())
        .ok_or("unsupported")?;
    if reserved(&chord) {
        return Err("reserved");
    }
    Ok(chord)
}

#[derive(Clone)]
pub(crate) struct Conflict {
    pub chord: String,
    pub owner: Binding,
    pub proposed: bool,
}

pub(crate) struct Row {
    pub source: String,
    pub command: Option<Command>,
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub status: &'static str,
    pub conflicts: Vec<Conflict>,
}

pub(crate) struct Plan {
    pub token: String,
    pub rows: Vec<Row>,
    pub selected: BTreeSet<String>,
    pub merge: bool,
    state: String,
}

impl Plan {
    pub fn count(&self) -> usize {
        self.rows.iter().filter(|r| r.status == "change").count()
    }
    pub fn conflict_count(&self) -> usize {
        self.rows.iter().filter(|r| r.status == "conflict").count()
    }
    pub fn cleared_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| r.status == "change" && r.after.is_empty())
            .count()
    }
    fn fingerprint(d: &Desk, source: &str) -> String {
        crate::mcp_session::digest_hex(&format!(
            "{:p}:{:?}:{:?}:{}",
            std::sync::Arc::as_ptr(&d.vault_session),
            d.workspace.hotkeys,
            d.layouts.shortcuts,
            source
        ))
    }
    pub fn current(&self, d: &Desk, source: &str) -> bool {
        self.state == Self::fingerprint(d, source)
    }

    pub fn build(
        d: &Desk,
        source: &str,
        merge: bool,
        only: Option<&BTreeSet<String>>,
    ) -> Result<Self, &'static str> {
        let mut rows = Vec::new();
        let mut selected = BTreeSet::new();
        for (id, entry) in vault::shortcut_import::parse(source)?.0 {
            let command = target(&id);
            let mut row = Row {
                source: id,
                command,
                before: Vec::new(),
                after: Vec::new(),
                status: "unknown",
                conflicts: Vec::new(),
            };
            if let Some(cmd) = command {
                row.before = cmd
                    .keys(&d.workspace)
                    .into_iter()
                    .map(str::to_owned)
                    .collect();
                row.status = "unsupported";
                if let Entry::Keys(keys) = entry
                    && keys.len() <= 16
                {
                    match keys.iter().map(key).collect::<Result<Vec<_>, _>>() {
                        Err(problem) => row.status = problem,
                        Ok(keys) => {
                            if merge {
                                row.after.clone_from(&row.before);
                            }
                            for k in keys {
                                if !row.after.contains(&k) {
                                    row.after.push(k)
                                }
                            }
                            let included = only.is_none_or(|ids| ids.contains(&row.source));
                            if included {
                                selected.insert(row.source.clone());
                            }
                            row.status = if !included {
                                "excluded"
                            } else if row.after == row.before {
                                "unchanged"
                            } else {
                                "change"
                            };
                        }
                    }
                }
            }
            rows.push(row);
        }
        if only.is_some_and(|ids| *ids != selected) {
            return Err("Select only supported source IDs from the preview");
        }
        // Evaluate final ownership as a set. Swaps are safe. If a blocked
        // change retains its old keys, reconsider every dependent change.
        loop {
            let replacing: BTreeSet<_> = rows
                .iter()
                .filter(|r| r.status == "change")
                .filter_map(|r| r.command.map(|c| c.id))
                .collect();
            let mut used: BTreeMap<String, Vec<Conflict>> = BTreeMap::new();
            let mut register = |chord: &str, owner: Binding, proposed: bool| {
                used.entry(chord.to_owned()).or_default().push(Conflict {
                    chord: chord.to_owned(),
                    owner,
                    proposed,
                });
            };
            for &cmd in COMMANDS.iter().filter(|c| !replacing.contains(c.id)) {
                for k in cmd.keys(&d.workspace) {
                    register(k, Binding::Command(cmd), false)
                }
            }
            for (name, keys) in &d.layouts.shortcuts {
                for k in keys {
                    register(k, Binding::Layout(name.clone()), false)
                }
            }
            for r in rows.iter().filter(|r| r.status == "change") {
                if let Some(cmd) = r.command {
                    for k in &r.after {
                        register(k, Binding::Command(cmd), !r.before.contains(k))
                    }
                }
            }
            let mut blocked = false;
            for r in rows.iter_mut().filter(|r| r.status == "change") {
                let Some(cmd) = r.command else { continue };
                for k in &r.after {
                    // A command keeping its own key has priority over a new claimant.
                    if r.before.contains(k) {
                        continue;
                    }
                    r.conflicts.extend(
                        used[k]
                            .iter()
                            .filter(|c| c.owner != Binding::Command(cmd))
                            .cloned(),
                    );
                }
                if !r.conflicts.is_empty() {
                    r.status = "conflict";
                    blocked = true;
                }
            }
            if !blocked {
                break;
            }
        }
        let state = Self::fingerprint(d, source);
        let token = crate::mcp_session::digest_hex(&format!("{state}:{merge}:{selected:?}"));
        Ok(Self {
            token,
            state,
            rows,
            selected,
            merge,
        })
    }
    pub fn commit(
        &self,
        d: &mut Desk,
        source: &str,
        cx: &mut Context<Desk>,
    ) -> Result<usize, &'static str> {
        if !self.current(d, source) {
            return Err("Bindings changed. Preview again");
        }
        if d.picker.is_some()
            || d.review.is_some()
            || d.move_progress.is_some()
            || d.recovery_in_progress()
        {
            return Err("Finish current operation first");
        }
        let mut next = d.workspace.clone();
        let count = self.count();
        if count == 0 {
            return Err("No changes to apply");
        }
        for r in self.rows.iter().filter(|r| r.status == "change") {
            let cmd = r.command.ok_or("Unknown command")?;
            if r.after == cmd.defaults {
                next.hotkeys.remove(cmd.id);
            } else {
                next.hotkeys.insert(cmd.id.into(), r.after.clone());
            }
        }
        d.v.save_workspace(&d.workspace, &next)
            .map_err(|_| "Could not save settings. Check the vault and preview again")?;
        d.workspace = next;
        cx.notify();
        Ok(count)
    }
}
