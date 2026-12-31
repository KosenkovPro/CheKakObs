use super::*;
use hotkeys::{Binding, Change, Transfer};

pub(super) enum Edit {
    Add(Binding, String),
    Transfer(Transfer),
    Reset(Binding, String),
}

impl Edit {
    pub(super) fn apply(self, desk: &mut Desk, cx: &mut Context<Desk>) -> Reply {
        if desk.picker.is_some()
            || desk.review.is_some()
            || desk.move_progress.is_some()
            || desk.recovery_in_progress()
        {
            return Err("Finish active operations first");
        }
        let (target, transferred) = match self {
            Self::Add(binding, chord) => {
                desk.bind_shortcut(binding.clone(), Change::Add(chord), cx)
                    .map_err(|_| "Assignment rejected. Refresh desktop_shortcuts")?;
                (binding, false)
            }
            Self::Reset(binding, token) => {
                desk.reassign_defaults(&binding, &token, cx)
                    .map_err(|_| "Reset rejected. Check all owners again")?;
                (binding, true)
            }
            Self::Transfer(plan) => {
                desk.transfer_shortcut(&plan, cx)
                    .map_err(|_| "Transfer rejected. Check both assignments again")?;
                (plan.target, true)
            }
        };
        Ok(
            json!({"applied":true,"transferred":transferred,"bindingToken":current_token(desk,&target)}),
        )
    }
}

pub(super) fn current_token(desk: &Desk, target: &Binding) -> Option<String> {
    hotkeys::shortcut_rows(&desk.layouts, &desk.workspace, desk.appearance.language)
        .find(|(b, _, _, _)| b == target)
        .and_then(|(b, _, keys, custom)| b.token(&desk.workspace, &keys, custom))
}

impl Preferences {
    pub(super) fn capture_action(
        &mut self,
        op: &str,
        a: &Value,
        desk: &Desk,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(Value, Option<Edit>), &'static str> {
        let chord = || {
            a["chord"]
                .as_str()
                .and_then(hotkeys::parse_chord)
                .ok_or("Expected a canonical chord")
        };
        match op {
            "captureHotkey" | "reviewReset" | "confirmReset" => {
                if op == "confirmReset" {
                    check_parameters(a, &["command", "resetToken", "reviewed"])?;
                } else {
                    check_parameters(a, &["command"])?;
                }
                let index = a["command"]
                    .as_u64()
                    .and_then(|i| usize::try_from(i).ok())
                    .ok_or("Expected command")?;
                let row = self
                    .navigation
                    .commands
                    .get(index)
                    .filter(|r| r["page"] == 5 && r["editable"] == true)
                    .ok_or("Choose a Hotkeys row")?;
                let (binding, _, _, _) = hotkeys::shortcut_rows(
                    &desk.layouts,
                    &desk.workspace,
                    desk.appearance.language,
                )
                .find(|(b, _, keys, custom)| {
                    let (kind, id) = b.identity();
                    b.editable(&desk.workspace)
                        && row["id"] == id
                        && row["kind"] == kind
                        && row["custom"] == *custom
                        && row["keys"] == json!(keys)
                        && (!matches!(b, Binding::Package(_))
                            || b.token(&desk.workspace, keys, *custom)
                                .is_some_and(|token| row["extensionToken"] == token))
                })
                .ok_or("Command changed. Refresh desktop_preferences")?;
                if op != "captureHotkey" {
                    let plan = hotkeys::ResetReview::for_binding(
                        &binding,
                        &desk.workspace,
                        &desk.layouts,
                        desk.appearance.language,
                    )
                    .filter(|plan| plan.snapshot() == row["resetReview"])
                    .ok_or("Reset owners changed. Refresh desktop_preferences")?;
                    if op == "confirmReset" {
                        if !plan.can_reassign
                            || row["reviewingReset"] != true
                            || self.reset_review.as_ref() != Some(&plan.token)
                            || a["resetToken"] != plan.token
                            || a["reviewed"] != true
                        {
                            return Err(
                                "Review the current owners and confirm the same resetToken",
                            );
                        }
                        return Ok((Value::Null, Some(Edit::Reset(binding, plan.token))));
                    }
                    if let Some(child) = self.command_child(index) {
                        self.body_scroll.scroll_to_item(child);
                    }
                    self.capture = None;
                    self.transfer = None;
                    self.error.clear();
                    self.reset_review = Some(plan.token.clone());
                    return Ok((plan.snapshot(), None));
                }
                if let Some(child) = self.command_child(index) {
                    self.body_scroll.scroll_to_item(child);
                }
                self.capture = Some(binding);
                self.transfer = None;
                self.reset_review = None;
                self.error.clear();
                self.capture_focus.focus(w, cx);
                w.activate_window();
                Ok((json!({"capturing":true}), None))
            }
            "enterFilter" => {
                check_parameters(a, &["chord"])?;
                self.filter_shortcuts(self.filter, Some(chord()?), cx);
                Ok((json!({"accepted":true}), None))
            }
            "enterHotkey" => {
                check_parameters(a, &["chord", "reviewed"])?;
                let target = self.capture.as_ref().ok_or("No active capture")?;
                let key = chord()?;
                // As with physical key input, a new chord supersedes the last proposal.
                if self.transfer.take().is_some() {
                    cx.notify();
                }
                if current_token(desk, target).is_none() {
                    return Err("Target unavailable");
                }
                if let Some(plan) = desk.shortcut_transfer(target, &key) {
                    self.transfer = Some(plan);
                    self.error.clear();
                    self.capture_focus.focus(w, cx);
                    return Ok((json!({"conflict":true,"applied":false}), None));
                }
                if hotkeys::usage(&desk.workspace, &desk.layouts, &key) != "free" {
                    return Err(
                        "Reserved, already assigned or not transferable. Check desktop_shortcuts",
                    );
                }
                if a["reviewed"] != true {
                    return Err("Confirm reviewed=true to save the available chord");
                }
                Ok((Value::Null, Some(Edit::Add(target.clone(), key))))
            }
            "confirmTransfer" => {
                check_parameters(a, &["reviewed", "sourceToken", "targetToken"])?;
                let plan = self.transfer.as_ref().ok_or("No pending conflict")?;
                if self.capture.as_ref() != Some(&plan.target)
                    || a["reviewed"] != true
                    || a["sourceToken"] != plan.source_token
                    || a["targetToken"] != plan.target_token
                {
                    return Err("Review the current conflict and repeat both binding tokens");
                }
                Ok((Value::Null, Some(Edit::Transfer(plan.clone()))))
            }
            _ => Err("Unknown hotkey action"),
        }
    }
}
