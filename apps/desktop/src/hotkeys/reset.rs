use super::*;
use serde_json::{Value, json};

struct Owner {
    chord: &'static str,
    binding: Binding,
    title: String,
    token: Option<String>,
}

pub(crate) struct ResetReview {
    command: Command,
    owners: Vec<Owner>,
    pub token: String,
    pub can_reassign: bool,
}

impl ResetReview {
    // Consider every holder of each default, including assignments hidden
    // by a module switch or an unavailable extension. Never edit layouts
    // alongside the workspace file in a single reset.
    pub fn for_binding(
        binding: &Binding,
        p: &Workspace,
        layouts: &vault::Layouts,
        lang: vault::UiLanguage,
    ) -> Option<Self> {
        let Binding::Command(cmd) = binding else {
            return None;
        };
        if cmd.defaults.is_empty() || !p.hotkeys.contains_key(cmd.id) {
            return None;
        }
        let mut owners = Vec::new();
        for &chord in cmd.defaults {
            for &other in COMMANDS
                .iter()
                .filter(|c| c.id != cmd.id && c.matches(p, chord))
            {
                let binding = Binding::Command(other);
                owners.push(Owner {
                    chord,
                    title: other.title_in(lang).to_owned(),
                    token: binding.token(p, &other.keys(p), p.hotkeys.contains_key(other.id)),
                    binding,
                });
            }
            for id in package_owners(p, chord) {
                let binding = Binding::Package(id.to_owned());
                let keys = p
                    .hotkeys
                    .get(id)?
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>();
                let token = binding.token(p, &keys, true);
                let title = p
                    .extensions
                    .iter()
                    .find_map(|pack| {
                        let package = &pack.package;
                        let command = package
                            .commands
                            .iter()
                            .find(|c| crate::extensions::command_id(&package.id, c) == id)?;
                        Some(format!("{} · {}", package.name, command.name))
                    })
                    .unwrap_or_else(|| id.to_owned());
                owners.push(Owner {
                    chord,
                    binding,
                    title,
                    token,
                });
            }
            for (name, keys) in &layouts.shortcuts {
                if keys.iter().any(|key| key == chord) {
                    owners.push(Owner {
                        chord,
                        binding: Binding::Layout(name.clone()),
                        token: None,
                        title: format!("{} · {name}", lang.text("Раскладка", "Workspace")),
                    });
                }
            }
        }
        if owners.is_empty() {
            return None;
        }
        let can_reassign = owners
            .iter()
            .all(|o| o.token.is_some() && !reserved(o.chord));
        let target = binding.token(p, &cmd.keys(p), true)?;
        let sources = owners
            .iter()
            .map(|o| (o.chord, o.binding.identity(), &o.token))
            .collect::<Vec<_>>();
        let token =
            crate::mcp_session::digest_hex(&json!(["resetTransfer", target, sources]).to_string());
        Some(Self {
            command: *cmd,
            owners,
            token,
            can_reassign,
        })
    }

    pub fn snapshot(&self) -> Value {
        let owners = self.owners.iter().map(|o| {
            let (kind, id) = o.binding.identity();
            json!({"chord":o.chord,"kind":kind,"id":id,"title":o.title,"transferable":o.token.is_some() && !reserved(o.chord)})
        }).collect::<Vec<_>>();
        json!({"owners":owners, "canReassign":self.can_reassign,
            "resetToken":self.can_reassign.then_some(&self.token)})
    }

    pub fn labels(&self) -> impl Iterator<Item = String> + '_ {
        self.owners
            .iter()
            .map(|o| format!("{} · {}", display_chord(o.chord), o.title))
    }
}

impl Desk {
    pub(crate) fn reassign_defaults(
        &mut self,
        binding: &Binding,
        token: &str,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        let plan = ResetReview::for_binding(binding, &self.workspace, &self.layouts, lang)
            .filter(|plan| plan.can_reassign && plan.token == token)
            .ok_or(lang.text(
                "Назначения изменились. Проверьте сброс ещё раз",
                "Bindings changed. Review the reset again",
            ))?;
        let mut next = self.workspace.clone();
        for owner in plan.owners {
            owner.binding.edit_workspace(
                &mut next,
                &self.layouts,
                Change::Remove(owner.chord.to_owned()),
            )?;
        }
        Binding::Command(plan.command).edit_workspace(&mut next, &self.layouts, Change::Reset)?;
        self.v.save_workspace(&self.workspace, &next)?;
        self.workspace = next;
        self.refresh_palette_pins(cx);
        cx.notify();
        Ok(())
    }
}
