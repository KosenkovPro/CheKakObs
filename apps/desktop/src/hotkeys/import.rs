use super::*;
use std::collections::{BTreeMap, BTreeSet};
use vault::shortcut_import::{Entry, Shortcut};

include!("../command_aliases.rs");

mod decode;

#[derive(Clone)]
pub(crate) struct Conflict {
    pub chord: String,
    pub owner: Binding,
    pub proposed: bool,
}

pub(crate) struct Row {
    pub source: String,
    pub command: Option<Command>,
    pub accepted: Vec<String>,
    pub indices: BTreeMap<String, Vec<usize>>,
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub status: &'static str,
    pub conflicts: Vec<Conflict>,
    pub problems: Vec<decode::Problem>,
}

impl Row {
    pub fn numbered_key(&self, chord: &str) -> String {
        let label = display_chord(chord);
        let Some(indices) = self.indices.get(chord) else {
            return label;
        };
        let numbers = indices
            .iter()
            .map(|n| format!("№{}", n + 1))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{numbers} · {label}")
    }

    pub fn partial(&self) -> bool {
        !self.problems.is_empty() && !self.accepted.is_empty()
    }

    pub fn selectable(&self) -> bool {
        self.command.is_some() && (self.problems.is_empty() || self.partial())
    }

    fn prepare(&mut self, merge: bool, included: bool, omitted: Option<&BTreeSet<String>>) {
        if !self.selectable() {
            if self.command.is_some() {
                self.status = if self.problems.iter().all(|p| p.reason == "reserved") {
                    "reserved"
                } else {
                    "unsupported"
                };
            }
            return;
        }
        // A missing binding is not evidence that the user wanted to clear
        // old ones. Mixed rows are always additive, even in replace mode.
        if merge || self.partial() || omitted.is_some() {
            self.after.clone_from(&self.before);
        }
        for chord in &self.accepted {
            if !omitted.is_some_and(|keys| keys.contains(chord)) && !self.after.contains(chord) {
                self.after.push(chord.clone());
            }
        }
        self.status = if !included {
            if self.partial() {
                "partial"
            } else {
                "excluded"
            }
        } else if self.after == self.before {
            "unchanged"
        } else {
            "change"
        };
    }
}

fn mark_alias_conflicts(rows: &mut [Row], selected: &BTreeSet<String>) {
    // Several generations of source IDs can describe one built-in. Never
    // let iteration order decide which shortcut set replaces the other.
    let mut active = BTreeMap::new();
    for row in rows.iter() {
        if selected.contains(&row.source)
            && let Some(command) = row.command
        {
            *active.entry(command.id).or_insert(0usize) += 1;
        }
    }
    for row in rows {
        if selected.contains(&row.source)
            && row
                .command
                .is_some_and(|c| active.get(c.id).is_some_and(|&n| n > 1))
        {
            row.status = "aliasConflict";
        }
    }
}

pub(crate) struct Plan {
    pub token: String,
    pub rows: Vec<Row>,
    pub selected: BTreeSet<String>,
    pub merge: bool,
    pub mappings: BTreeMap<String, String>,
    pub omitted: BTreeMap<String, BTreeSet<String>>,
    pub picker: Option<usize>,
    state: String,
}

impl Plan {
    pub fn count(&self) -> usize {
        self.rows.iter().filter(|r| r.status == "change").count()
    }
    pub(crate) fn describe_row(&self, r: &Row, d: &Desk) -> serde_json::Value {
        use serde_json::json;

        let conflicts = r
            .conflicts
            .iter()
            .map(|c| {
                let (kind, id) = match &c.owner {
                    Binding::Command(cmd) => ("command", cmd.id),
                    Binding::Package(id) => ("extension", id.as_str()),
                    Binding::Layout(name) => ("layout", name.as_str()),
                };
                json!({"chord":c.chord,"indices":r.indices.get(&c.chord),"kind":kind,"id":id,"proposed":c.proposed})
            })
            .collect::<Vec<_>>();
        let supported = r.selectable();
        let aliases = self
            .rows
            .iter()
            .filter(|other| {
                r.status == "aliasConflict"
                    && other.status == "aliasConflict"
                    && other.command == r.command
                    && other.source != r.source
            })
            .map(|row| row.source.as_str())
            .collect::<Vec<_>>();
        let module = r
            .command
            .and_then(|c| c.action().owner_module(&d.workspace));
        json!({
            "module":module.map(|m|m.setting()), "moduleDisabled":module.is_some_and(|m|!m.active(&d.workspace)),
            "manual":self.mappings.contains_key(&r.source),"canMap":self.can_map(r),
            "partial":r.partial(),"acceptedKeys":r.accepted,"keyIndices":r.indices,
            "displayKeys":r.accepted.iter().map(|key|display_chord(key)).collect::<Vec<_>>(),
            "omittedKeys":self.omitted.get(&r.source).into_iter().flatten().collect::<Vec<_>>(),
            "additive":self.merge || r.partial() || self.omitted.contains_key(&r.source),
            "unmappedKeys":(r.status=="unknown" && (r.problems.is_empty() || r.partial())).then_some(&r.accepted),
            "sourceId":r.source,"command":r.command.map(|c|c.id),"title":r.command.map(|c|c.title_in(d.appearance.language)),
            "selectable":supported,"selected":self.selected.contains(&r.source),"conflicts":conflicts,"aliasSources":aliases,
            "problems":r.problems.iter().map(|p|json!({"index":p.index,"lastIndex":p.last_index,"input":p.input,"normalized":p.normalized,"reason":p.reason})).collect::<Vec<_>>(),
            "status":r.status,"before":r.before,"after":supported.then_some(&r.after)
        })
    }
    pub fn conflict_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| matches!(r.status, "conflict" | "aliasConflict"))
            .count()
    }
    pub fn cleared_count(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| r.status == "change" && r.after.is_empty())
            .count()
    }
    fn fingerprint(d: &Desk, source: &str) -> String {
        crate::mcp_session::digest_hex(&format!(
            "{:p}:{:?}:{:?}:{:?}:{}",
            std::sync::Arc::as_ptr(&d.vault_session),
            d.workspace.hotkeys,
            d.layouts.shortcuts,
            COMMANDS
                .iter()
                .filter_map(|c| c
                    .action()
                    .disabled_module(&d.workspace)
                    .map(|m| (c.id, m.setting())))
                .collect::<Vec<_>>(),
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
        Self::mapped(d, source, merge, only, &BTreeMap::new(), &BTreeMap::new())
    }

    pub fn bulk_selection(&self, enable: bool) -> BTreeSet<String> {
        if !enable {
            return BTreeSet::new();
        }
        // Preserve deliberate choices without silently opting in to any
        // partially supported source during a bulk selection.
        self.rows
            .iter()
            .filter(|r| r.selectable() && (!r.partial() || self.selected.contains(&r.source)))
            .map(|r| r.source.clone())
            .collect()
    }

    pub fn can_map(&self, row: &Row) -> bool {
        self.mappings.contains_key(&row.source)
            || (row.status == "unknown" && !row.accepted.is_empty())
    }

    pub fn assign(
        &mut self,
        d: &Desk,
        source: &str,
        index: usize,
        command: Option<&str>,
    ) -> Result<(), &'static str> {
        if !self.current(d, source) {
            return Err("Stale shortcut preview");
        }
        let row = self
            .rows
            .get(index)
            .filter(|r| self.can_map(r))
            .ok_or("Not a mappable source")?;
        let mut mappings = self.mappings.clone();
        let mut selected = self.selected.clone();
        if let Some(command) = command {
            mappings.insert(row.source.clone(), command.to_owned());
            if !row.partial() {
                selected.insert(row.source.clone());
            }
        } else {
            mappings.remove(&row.source);
            selected.remove(&row.source);
        }
        let mut omitted = self.omitted.clone();
        if command.is_none() {
            omitted.remove(&row.source);
        }
        *self = Self::mapped(d, source, self.merge, Some(&selected), &mappings, &omitted)?;
        Ok(())
    }

    pub fn select_key(
        &mut self,
        d: &Desk,
        source: &str,
        index: usize,
        chord: &str,
        include: bool,
    ) -> Result<(), &'static str> {
        if !self.current(d, source) || self.picker.is_some() {
            return Err("Refresh shortcut preview");
        }
        let row = self
            .rows
            .get(index)
            .filter(|r| {
                r.selectable() && r.accepted.len() > 1 && r.accepted.iter().any(|key| key == chord)
            })
            .ok_or("Expected a key from a multi-key row")?;
        let mut omitted = self.omitted.clone();
        let keys = omitted.entry(row.source.clone()).or_default();
        if include {
            keys.remove(chord);
            if keys.is_empty() {
                omitted.remove(&row.source);
            }
        } else {
            keys.insert(chord.to_owned());
        }
        *self = Self::mapped(
            d,
            source,
            self.merge,
            Some(&self.selected),
            &self.mappings,
            &omitted,
        )?;
        Ok(())
    }

    pub fn mapped(
        d: &Desk,
        source: &str,
        merge: bool,
        only: Option<&BTreeSet<String>>,
        mappings: &BTreeMap<String, String>,
        omitted: &BTreeMap<String, BTreeSet<String>>,
    ) -> Result<Self, &'static str> {
        let mut rows = Vec::new();
        let mut selected = BTreeSet::new();
        let entries = vault::shortcut_import::parse(source)?.0;
        if mappings
            .keys()
            .any(|id| !entries.contains_key(id) || target(id).is_some())
        {
            return Err("Map only unknown source commands from this preview");
        }
        if omitted.keys().any(|id| !entries.contains_key(id)) {
            return Err("Unknown source for omitted shortcut");
        }
        let mut assigned = BTreeMap::new();
        for (id, entry) in entries {
            let manual = mappings.get(&id);
            let command = if let Some(dest) = manual {
                Some(
                    COMMANDS
                        .iter()
                        .find(|c| c.id == dest.as_str())
                        .copied()
                        .ok_or("Unknown built-in command")?,
                )
            } else {
                target(&id)
            };
            if let Some(cmd) = command
                && let Some(previous_manual) = assigned.insert(cmd.id, manual.is_some())
                && (previous_manual || manual.is_some())
            {
                return Err("A command can appear only once in the import");
            }
            let mut indices = BTreeMap::new();
            let (accepted, problems) = decode::decode(entry, &mut indices);
            if manual.is_some() && accepted.is_empty() {
                return Err("Cannot map a source without usable shortcuts");
            }
            let mut row = Row {
                source: id,
                command,
                accepted,
                indices,
                before: Vec::new(),
                after: Vec::new(),
                status: "unknown",
                conflicts: Vec::new(),
                problems,
            };
            if let Some(cmd) = command {
                row.before = cmd
                    .keys(&d.workspace)
                    .into_iter()
                    .map(str::to_owned)
                    .collect();
            }
            let included =
                row.selectable() && only.map_or(!row.partial(), |ids| ids.contains(&row.source));
            let skipped = omitted.get(&row.source);
            if let Some(keys) = skipped
                && (!row.selectable()
                    || keys.is_empty()
                    || keys.len() >= row.accepted.len()
                    || keys.iter().any(|key| !row.accepted.contains(key)))
            {
                return Err("Omit only known shortcuts and keep at least one per command");
            }
            row.prepare(merge, included, skipped);
            if included {
                selected.insert(row.source.clone());
            }
            rows.push(row);
        }
        if only.is_some_and(|ids| *ids != selected) {
            return Err("Select only supported source IDs from the preview");
        }
        mark_alias_conflicts(&mut rows, &selected);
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
            for (id, keys) in &d.workspace.hotkeys {
                if id.starts_with("package:") {
                    for k in keys {
                        register(k, Binding::Package(id.clone()), false);
                    }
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
        let token = crate::mcp_session::digest_hex(&format!(
            "{state}:{merge}:{selected:?}:{mappings:?}:{omitted:?}"
        ));
        Ok(Self {
            token,
            mappings: mappings.clone(),
            omitted: omitted.clone(),
            picker: None,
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
        d.refresh_palette_pins(cx);
        cx.notify();
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_catalog_resolves_and_round_trips() {
        let mut seen = BTreeSet::new();
        for &(source, id) in IMPORT_IDS {
            assert!(seen.insert(source), "{source}");
            let cmd = target(source).expect(source);
            assert_eq!(cmd.id, id);
            assert_eq!(Command::lookup(&cmd.action()).map(|c| c.id), Some(id));
            assert!(matches_source(id, source, true));
        }
        assert!(matches!(
            target("editor:toggle-source").unwrap().action(),
            Cmd::ToggleSourceMode
        ));
        assert!(matches!(
            target("markdown:toggle-preview").unwrap().action(),
            Cmd::Read
        ));
    }

    #[test]
    fn selecting_one_alias_keeps_unrelated_commands_available() {
        let mut rows = [
            "app:go-to-tab-1",
            "workspace:goto-tab-1",
            "workspace:goto-tab-2",
        ]
        .map(|source| Row {
            source: source.into(),
            command: target(source),
            accepted: vec![],
            indices: BTreeMap::new(),
            before: vec![],
            after: vec![],
            status: "change",
            conflicts: vec![],
            problems: vec![],
        });
        let mut selected = rows
            .iter()
            .map(|r| r.source.clone())
            .collect::<BTreeSet<_>>();
        mark_alias_conflicts(&mut rows, &selected);
        assert_eq!(
            rows.each_ref().map(|r| r.status),
            ["aliasConflict", "aliasConflict", "change"]
        );
        selected.remove(&rows[0].source);
        rows[0].status = "excluded";
        rows[1].status = "change";
        mark_alias_conflicts(&mut rows, &selected);
        assert_eq!(
            rows.each_ref().map(|r| r.status),
            ["excluded", "change", "change"]
        );
    }
}
