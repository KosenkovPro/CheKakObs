use super::*;
use crate::properties::form_mcp::{CLOSED, Command, State};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
impl Popout {
    pub(crate) fn mcp_follow_property(
        &mut self,
        jump: &crate::properties::mirror::Jump,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if self.pending_property.is_some() || !self.follow_property(jump, w, cx) {
            return Err("Property action refused. Refresh desktop_views and desktop_properties");
        }
        Ok(json!({
            "state":"dispatched",
            "formPending":self.pending_property.is_some(),
            "formOpen":self.field_sheet.as_ref().is_some_and(|sheet| sheet.edit.is_some()),
        }))
    }

    pub(crate) fn property_form_mcp(
        &mut self,
        id: EntityId,
        pages: &mut crate::properties::form_mcp::Pages,
        tool: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let h = w.window_handle();
        let sheet = self.field_sheet.as_ref().ok_or(CLOSED)?;
        let src = &sheet.source;
        let form = sheet.edit.as_ref().ok_or(CLOSED)?;
        if self.id != Some(id)
            || src.id != id
            || !w.is_window_active()
            || self.blank.active.is_some()
            || self.blank.quick.is_some()
            || self.palette.is_some()
            || self.link_choice.is_some()
            || self.picture.is_some()
            || cx.has_active_drag()
            || form.composing(cx)
        {
            return Err("Focus the property form and finish input first");
        }
        let desk = self.desk.upgrade().ok_or(CLOSED)?;
        self.sync_field_completion(&desk, cx);
        let d = desk.read(cx);
        if d.jump_busy(cx) || d.picker.is_some() || d.rename.is_some() || d.deleting.is_some() {
            return Err("Finish current operation first");
        }
        let current = d.workspace.properties
            && self.readers.contains_key(&id) == src.reading
            && !d.window_slides.contains_key(&h.window_id())
            && src.valid_origin(d, h, cx)
            && d.window_tab(h).is_some_and(|t| {
                src.current(t, cx)
                    && t.conflict.is_none()
                    && !t.opening
                    && t.e.read(cx).is_editable()
                    && !t.e.read(cx).is_composing()
            });
        let op = form.action;
        let removal = removal_action(op, form.kind == Some(Format::List)).filter(|action| {
            !form.pending(cx)
                && (*action != Op::Delete
                    || src
                        .fields
                        .as_ref()
                        .is_ok_and(|fields| yaml::can_delete_field(fields, &form.key)))
        });
        let kind = form.input_kind(src);
        let state = State {
            path: &src.path,
            revision: if current {
                &d.window_tab(h).ok_or(CLOSED)?.n.rev
            } else {
                &src.revision
            },
            snapshot: &src.text,
            key: &form.key,
            action: op,
            draft: &form.draft,
            name: matches!(op, Op::Add(_) | Op::Rename).then_some(&form.name),
            value: matches!(op, Op::Add(_) | Op::Append | Op::Value(_)).then_some(&form.value),
            identity: form.name.entity_id(),
            current,
            error: sheet.error.as_deref(),
            manual: form.manual_type,
            inline: false,
            boolean: kind == Some(Format::Boolean),
            datetime: kind == Some(Format::DateTime),
            month: if matches!(kind, Some(Format::Date | Format::DateTime)) {
                form.month
                    .clone()
                    .or_else(|| vault::Journal::default().clock_text(false).ok())
            } else {
                None
            },
            value_info: form.completion.value_info(),
            links: if current
                && matches!(
                    op,
                    Op::Add(Format::Text | Format::List) | Op::Value(_) | Op::Append
                ) {
                form.completion.choices(d, &form.value, cx)
            } else {
                Some(vec![])
            },
            selected_name: form.completion.selected_name(&form.name, cx),
            name_coverage: d.sidebar.catalog.name_coverage(&d.v),
            suggestions: if current && matches!(op, Op::Add(_)) {
                d.property_options(&form.name.read(cx).value(), &form.existing)
            } else {
                vec![]
            },
            removable: removal.is_some(),
        };
        let command = pages.command(&state, tool, a, cx)?;
        if let Command::Value(text) = &command
            && matches!(
                a["operation"].as_str(),
                Some("chooseLink" | "chooseTag" | "chooseValueSuggestion")
            )
            && !form.completion.accepts(d, &form.value, text, cx)
        {
            cx.notify();
            return Err("Suggestion changed. Read desktop_property_form again.");
        }
        let sheet = self.field_sheet.as_mut().ok_or(CLOSED)?;
        let form = sheet.edit.as_mut().ok_or(CLOSED)?;
        match command {
            Command::Read(data) => return Ok(data),
            Command::Input(change) => return change.run(w, cx),
            Command::History(input, undo) => {
                return crate::properties::form_mcp::history(input, undo, w, cx);
            }
            Command::Cancel => {
                self.dismiss_fields(cx);
                return Ok(json!({"state":"cancelled"}));
            }
            Command::Apply => {
                self.save_field(w, cx);
                return Ok(match &self.field_sheet {
                    Some(sheet) => json!({"state":"error","error":sheet.error}),
                    None => json!({"state":"applied"}),
                });
            }
            Command::Stage(action) => self.stage_field(action, w, cx),
            Command::Name(name) => self.set_field_name(name, w, cx),
            Command::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                return Ok(json!({"state":"copied"}));
            }
            Command::Expand => return Err(CLOSED),
            Command::Date(pick) => {
                let step = matches!(pick, crate::properties::DatePick::Step(_));
                self.pick_field_date(pick, w, cx);
                if step
                    && let Some(error) = self.field_sheet.as_ref().and_then(|s| s.error.as_ref())
                {
                    return Ok(json!({"state":"error","error":error}));
                }
            }
            Command::HighlightName(name) => form.completion.highlight_name(&form.name, name, cx),
            Command::HighlightLink(text) => form.completion.highlight(text.as_deref()),
            Command::Value(value) => self.choose_field_value(&value, w, cx),
            Command::Format(kind) => {
                form.manual_type = true;
                form.action = if matches!(op, Op::Add(_)) {
                    Op::Add(kind)
                } else {
                    Op::Convert(kind)
                };
                sheet.error = None;
            }
            Command::Remove => {
                let source = sheet.source.clone();
                let key = form.key.clone();
                self.pick_field(source, Pick::Edit(key, removal.ok_or(CLOSED)?), w, cx);
            }
        }
        cx.notify();
        Ok(json!({"state":"updated"}))
    }
}
