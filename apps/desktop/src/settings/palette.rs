use super::*;
use crate::mcp_session::{digest_hex, record_page};
use Setting::*;
use hotkeys::Binding;
use serde_json::{Value, json};

pub(super) struct Row {
    pub title: String,
    pub pin: Option<usize>,
    pub recent: Option<usize>,
    pub toggle: Setting,
    pub raise: Option<Setting>,
    pub lower: Option<Setting>,
    pub forget: Option<Setting>,
    pub(super) kind: &'static str,
    pub(super) id: String,
    key: Option<String>,
    action: Cmd,
}
impl Row {
    pub fn matches(&self, query: &str) -> bool {
        self.title.to_lowercase().contains(query) || self.id.to_lowercase().contains(query)
    }
}

impl Desk {
    pub(super) fn palette_settings(&self) -> Vec<Row> {
        let p = &self.workspace;
        let mut rows = hotkeys::shortcut_rows(&self.layouts, p, self.appearance.language)
            .filter(|(binding, ..)| binding.editable(p))
            .map(|(binding, title, _, _)| {
                let (kind, id, key, action, toggle, raise) = match binding {
                    Binding::Command(c) => (
                        "command",
                        c.id.to_owned(),
                        Some(c.id.to_owned()),
                        c.action(),
                        PinCommand(c),
                        RaiseCommand(c),
                    ),
                    Binding::Package(id) => (
                        "extension",
                        id.clone(),
                        Some(id.clone()),
                        crate::extensions::command(p, &id).expect("package row from workspace"),
                        PackagePin(id.clone(), false),
                        PackagePin(id, true),
                    ),
                    Binding::Layout(name) => (
                        "layout",
                        name.clone(),
                        self.layouts.command_ids.get(&name).cloned(),
                        Cmd::LoadLayout(name.clone()),
                        LayoutPin(name.clone(), false),
                        LayoutPin(name, true),
                    ),
                };
                let pin = key
                    .as_ref()
                    .and_then(|k| p.pinned_commands.iter().position(|v| v == k));
                let recent = key
                    .as_ref()
                    .and_then(|k| p.recent_commands.iter().position(|v| v == k));
                let forget = key.clone().filter(|_| recent.is_some()).map(ForgetCommand);
                Row {
                    kind,
                    id,
                    key,
                    title,
                    action,
                    pin,
                    recent,
                    toggle,
                    raise: pin.map(|_| raise),
                    lower: None,
                    forget,
                }
            })
            .collect::<Vec<_>>();
        rows.sort_by(|a, b| {
            a.pin
                .unwrap_or(usize::MAX)
                .cmp(&b.pin.unwrap_or(usize::MAX))
                .then_with(|| a.title.cmp(&b.title))
        });
        // Moving down swaps exactly the same visible pair as raising the next item.
        for i in 1..rows.len() {
            if rows[i].pin.is_none() {
                break;
            }
            rows[i - 1].lower = rows[i].raise.clone();
        }
        if let Some(first) = rows.first_mut() {
            first.raise = None;
        }
        rows
    }

    pub(super) fn palette_token(&self, rows: &[Row]) -> String {
        digest_hex(
            &json!([
                format!("{:p}", Arc::as_ptr(&self.vault_session)),
                self.workspace
                    .extensions
                    .iter()
                    .map(|pack| pack.key())
                    .collect::<Vec<_>>(),
                self.workspace.pinned_commands,
                self.workspace.recent_commands,
                rows.iter()
                    .map(|r| (&r.kind, &r.id, &r.key))
                    .collect::<Vec<_>>()
            ])
            .to_string(),
        )
    }

    pub(crate) fn palette_page(
        &self,
        a: &Value,
        context: &str,
        available: impl Fn(&Cmd) -> bool,
    ) -> chekakobs_mcp::Reply {
        let rows = self.palette_settings();
        let token = self.palette_token(&rows);
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (offset > 0 || a.get("token").is_some() || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err("Palette changed. Refresh desktop_palette.");
        }
        let query = a["filter"].as_str().unwrap_or("").trim().to_lowercase();
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let mut filtered = rows
            .iter()
            .filter(|r| {
                r.matches(&query)
                    && match a["category"].as_str() {
                        Some("pinned") => r.pin.is_some(),
                        Some("recent") => r.recent.is_some(),
                        _ => true,
                    }
            })
            .collect::<Vec<_>>();
        if a["category"] == "recent" {
            filtered.sort_by_key(|r| r.recent);
        }
        let total = filtered.len();
        if offset > total {
            return Err("Invalid offset");
        }
        let (items,next)=record_page(a,offset,total,filtered.into_iter().skip(offset).take(limit).map(|r|
            {
                let enabled = available(&r.action);
                let mut item = json!({"kind":r.kind,"id":r.id,"title":r.title,"enabled":enabled,"pinIndex":r.pin,"recentIndex":r.recent,"canRaise":r.raise.is_some(),"canLower":r.lower.is_some()});
                if let Cmd::Extension(_, command) = &r.action {
                    item["builtin"] = json!(command.action);
                    if enabled {
                        item["targetToken"] = json!(shortcut_token(&token, context, &r.id));
                    }
                }
                item
            }
        ))?;
        Ok(
            json!({"items":items,"total":total,"nextOffset":next,"token":token,"recentCount":self.workspace.recent_commands.len()}),
        )
    }

    pub(crate) fn checked_shortcut(&self, a: &Value, context: &str) -> Result<Cmd, &'static str> {
        let id = a["id"].as_str().ok_or("Missing shortcut id")?;
        let rows = self.palette_settings();
        let token = self.palette_token(&rows);
        if a["reviewed"] != true
            || a["token"] != token
            || a["targetToken"] != shortcut_token(&token, context, id)
        {
            return Err("Review the current desktop_palette target first");
        }
        rows.into_iter()
            .find(|r| r.kind == "extension" && r.id == id)
            .map(|r| r.action)
            .ok_or("Unknown declarative shortcut")
    }

    pub(crate) fn mcp_palette_settings(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        if self.v.name().is_none() {
            return Err("Open a workspace first");
        }
        // Bind shortcuts to the main selection without enumerating every tab
        // or invalidating an agent's independent desktop_views snapshot.
        let context = std::cell::LazyCell::new(|| {
            digest_hex(
                &json!([
                    self.active,
                    self.active_file_path(),
                    self.web.active,
                    self.empty_index(),
                    self.graph.as_ref().map(|g| g.tab_key()),
                    self.selected_link(false)
                        .map(|link| format!("{:p}", std::rc::Rc::as_ptr(link))),
                    self.tabs
                        .get(self.active)
                        .map(|t| (format!("{:?}", t.e.entity_id()), &t.n.path)),
                    format!("{:p}", Arc::as_ptr(&self.main_links[0].group))
                ])
                .to_string(),
            )
        });
        if name == "desktop_palette" {
            return self.palette_page(a, &context, |cmd| self.enabled(cmd));
        }
        if self.mcp_dialog_open()
            || self.picker.is_some()
            || self.recovery_in_progress()
            || self.move_progress.is_some()
        {
            return Err("Finish current operation or close the picker first");
        }
        if name == "desktop_follow_shortcut" {
            if self.mcp_dialog_except_picker() || cx.has_active_drag() {
                return Err("Finish current operation before following a shortcut");
            }
            let shortcut = self.checked_shortcut(a, &context)?;
            let Cmd::Extension(package, command) = &shortcut else {
                return Err("Expected a declarative shortcut");
            };
            if !self.enabled(&shortcut) {
                return Err("Shortcut no longer available");
            }
            // Only dispatch the resolved native action. No plugin runtime or arbitrary command IDs.
            let action = self
                .extension_action(package, command)
                .ok_or("Target unavailable")?;
            self.remember_command(&shortcut);
            self.action(action, w, cx);
            cx.notify();
            return Ok(
                json!({"dispatched":true,"id":crate::extensions::command_id(package,command),"builtin":command.action}),
            );
        }
        let rows = self.palette_settings();
        if a["token"] != self.palette_token(&rows) {
            return Err("Palette changed. Refresh desktop_palette.");
        }
        let change = if a["operation"] == "clearRecent" {
            if a.get("kind").is_some() || a.get("id").is_some() {
                return Err("Omit kind and id to clear all recent commands");
            }
            ClearRecent
        } else {
            let row = rows
                .into_iter()
                .find(|r| a["kind"] == r.kind && a["id"] == r.id)
                .ok_or("Unknown palette item")?;
            match a["operation"].as_str() {
                Some("pin") if row.pin.is_none() => row.toggle,
                Some("unpin") if row.pin.is_some() => row.toggle,
                Some("raise") => row.raise.ok_or("Cannot raise this item")?,
                Some("lower") => row.lower.ok_or("Cannot lower this item")?,
                Some("forget") => row.forget.ok_or("Not a recent command")?,
                _ => return Err("Unavailable palette operation"),
            }
        };
        self.change_setting(change, w, cx)
            .map_err(|_| "Could not save palette settings. Refresh desktop_palette.")?;
        Ok(json!({"saved":true}))
    }
}

fn shortcut_token(token: &str, context: &str, id: &str) -> String {
    digest_hex(&json!([token, context, id]).to_string())
}
