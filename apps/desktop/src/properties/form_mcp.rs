use super::*;
use crate::mcp_session::{check_parameters, digest_hex};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

pub(crate) const CLOSED: &str = "Open a property edit form in the requested window first";
const STALE: &str = "Property form changed. Refresh desktop_property_form";
const INVALID: &str = "Unavailable property form operation or input";
// Keep at most one large form per stdio client. The stamp covers the immutable
// form identity, live inputs, revision, view and currently available controls.
#[derive(Default)]
pub(crate) struct Pages {
    large: Option<Pending>,
}
struct Pending {
    stamp: String,
    token: String,
    raw: String,
    review: Option<String>,
    next: usize,
}
impl Pending {
    fn read(&mut self, state: &State<'_>, offset: usize) -> Result<Command, &'static str> {
        if offset != self.next || offset >= self.raw.len() {
            return Err("Use nextOffset from the preceding form page or restart at zero");
        }
        let end = self
            .raw
            .floor_char_boundary((offset + 24 * 1024).min(self.raw.len()));
        let done = end == self.raw.len();
        self.next = end;
        Ok(Command::Read(json!({
            "path":state.path,"revision":state.revision,"token":self.token,
            "paged":true,"bytes":self.raw.len(),"offset":offset,
            "fragment":&self.raw[offset..end],"nextOffset":(!done).then_some(end),
            "review":if done {self.review.as_deref()}else{None}
        })))
    }
}
impl Pages {
    pub fn command(
        &mut self,
        state: &State<'_>,
        tool: &str,
        a: &Value,
        cx: &App,
    ) -> Result<Command, &'static str> {
        let cmd = state.command(self, tool, a, cx)?;
        if !matches!(cmd, Command::Read(_) | Command::Copy(_))
            && self.large.as_ref().is_some_and(|p| a["token"] == p.token)
        {
            self.large = None;
        }
        Ok(cmd)
    }
}
pub(super) fn field_selection(input: &Entity<InputState>, cx: &App) -> Value {
    let field = input.read(cx);
    let range = field.selected_range();
    let (undo, redo) = field.field_history_steps();
    json!({"start":range.start,"end":range.end,"reversed":field.is_selection_reversed(),"bytes":field.text().len(),"undo":undo,"redo":redo})
}

pub(crate) struct InputChange {
    input: Entity<InputState>,
    range: std::ops::Range<usize>,
    reversed: bool,
    replacement: Option<(String, String)>,
}
pub(crate) fn history(
    input: Entity<InputState>,
    undo: bool,
    w: &mut Window,
    cx: &mut App,
) -> Reply {
    input.update(cx, |field, cx| {
        if !field.replay_field_step(undo, w, cx) {
            return Err(INVALID);
        }
        field.focus(w, cx);
        Ok(json!({"state":"updated"}))
    })
}
impl InputChange {
    pub(super) fn checked(
        input: &Entity<InputState>,
        mut previous: String,
        range: std::ops::Range<usize>,
        reversed: bool,
        replacement: Option<String>,
    ) -> Result<Self, &'static str> {
        previous.get(range.clone()).ok_or(INVALID)?;
        let replacement = if let Some(text) = replacement {
            previous.replace_range(range.clone(), &text);
            if previous.chars().any(char::is_control) {
                return Err(INVALID);
            }
            Some((text, previous))
        } else {
            None
        };
        Ok(Self {
            input: input.clone(),
            range,
            reversed,
            replacement,
        })
    }

    pub fn run(self, w: &mut Window, cx: &mut App) -> Reply {
        self.input.update(cx, |field, cx| {
            if field.is_composing() || !field.is_editable() {
                return Err(INVALID);
            }
            field.focus(w, cx);
            field.set_selected_range_with_direction(self.range.clone(), self.reversed, cx);
            if field.selected_range() != self.range {
                return Err("Selection adjusted to a text boundary. Refresh the input state");
            }
            if let Some((replacement, expected)) = self.replacement {
                field.replace(replacement, w, cx);
                if field.value().as_ref() != expected {
                    return Err("Input changed. Check the draft before continuing");
                }
            }
            Ok(json!({"state":"updated"}))
        })
    }
}
pub(crate) enum Command {
    Input(InputChange),
    History(Entity<InputState>, bool),
    Read(Value),
    Name(String),
    HighlightLink(Option<String>),
    HighlightName(Option<String>),
    Stage(DraftAction),
    Value(String),
    Format(Format),
    Date(DatePick),
    Expand,
    Copy(String),
    Cancel,
    Apply,
    Remove,
}

pub(crate) struct State<'a> {
    pub path: &'a str,
    pub revision: &'a str,
    pub snapshot: &'a Rope,
    pub key: &'a str,
    pub action: Op,
    pub draft: &'a super::ListDraft,
    pub name: Option<&'a Entity<InputState>>,
    pub value: Option<&'a Entity<InputState>>,
    pub identity: EntityId,
    pub current: bool,
    pub error: Option<&'a str>,
    pub removable: bool,
    pub manual: bool,
    pub inline: bool,
    pub boolean: bool,
    pub datetime: bool,
    pub month: Option<String>,
    pub suggestions: Vec<(String, Format)>,
    pub name_coverage: Option<Result<usize, ()>>,
    pub selected_name: Option<String>,
    pub links: Option<super::completion::Choices>,
    pub value_info: Option<super::completion::ValueInfo>,
}
impl State<'_> {
    fn command(
        &self,
        pages: &mut Pages,
        tool: &str,
        a: &Value,
        cx: &App,
    ) -> Result<Command, &'static str> {
        let input = |e: &Entity<InputState>| e.read(cx).value().to_string();
        let name = self.name.map(input);
        let value = self.value.map(input);
        let op = self.action;
        let (action, format, item, to) = match op {
            Op::Add(f) => ("add", Some(f), None, None),
            Op::Convert(f) => ("convert", Some(f), None, None),
            Op::Rename => ("rename", None, None, None),
            Op::Delete => ("removeProperty", None, None, None),
            Op::RemoveItem(i) => ("removeItem", None, Some(i), None),
            Op::MoveItem { from, to } => ("moveItem", None, Some(from), Some(to)),
            Op::MoveProperty(to) => ("moveProperty", None, None, Some(to)),
            Op::Append => ("append", None, None, None),
            Op::Value(i) => ("set", None, Some(i), None),
        };
        let key = if matches!(op, Op::Add(_)) {
            name.as_deref().unwrap_or("")
        } else {
            self.key
        };
        let text = if op == Op::Rename {
            name.as_deref()
        } else {
            value.as_deref()
        }
        .unwrap_or("");
        let mut out = json!({"path":self.path,"revision":self.revision,"property":self.key,"action":action,"format":format,"item":item,"to":to,"name":name,"value":value,"manualType":self.manual,"current":self.current,"canRemove":self.removable,"error":self.error});
        let selection = |e: &Entity<InputState>| field_selection(e, cx);
        out["nameSelection"] = json!(self.name.map(selection));
        out["valueSelection"] = json!(self.value.map(selection));
        let visible = self.current && !self.inline;
        let calendar = self
            .month
            .as_deref()
            .filter(|_| visible && value.is_some())
            .and_then(|date| yaml::month(date, 0));
        let adjacent = |step| {
            calendar
                .as_ref()
                .and_then(|m| yaml::month(&m.first.to_string(), step))
                .map(|m| m.first.to_string())
        };
        let days = calendar
            .as_ref()
            .map(|m| {
                (1..=m.days)
                    .map(|day| format!("{}-{day:02}", &m.first.to_string()[..7]))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let today = calendar
            .as_ref()
            .and_then(|_| vault::Journal::default().clock_text(false).ok());
        let clock = visible && self.datetime && value.is_some();
        let boolean = visible && self.boolean && value.is_some();
        out["inline"] = json!(self.inline);
        let list = self.current && self.draft.enabled(op);
        let can_stage = list && self.draft.can_stage(text);
        out["listDraft"] = json!(list);
        out["stagedValues"] = json!(self.draft.items);
        out["editingIndex"] = json!(self.draft.editing.as_ref().map(|edit| edit.index));
        out["pendingValue"] = json!(self.draft.editing.as_ref().map(|edit| &edit.pending));
        out["canStage"] = json!(can_stage);
        let tag_field = vault::tags::tag_key(key.trim());
        let ordinary = self.value_info.is_some();
        out["linksPending"] = json!(!tag_field && !ordinary && self.links.is_none());
        out["valuesPending"] = json!(self.value_info.is_some_and(|info| info.pending));
        out["valuesSkipped"] = json!(self.value_info.map(|info| info.skipped));
        out["valuesTruncated"] = json!(self.value_info.is_some_and(|info| info.truncated));
        out["valuesUnavailable"] = json!(self.value_info.is_some_and(|info| info.unavailable));
        out["valueSuggestions"] = json!(
            self.links
                .iter()
                .flatten()
                .filter(|row| row.value_count.is_some())
                .map(|row| json!({"text":row.text,"selected":row.selected,
                    "noteCount":row.value_count,"excluded":row.excluded}))
                .collect::<Vec<_>>()
        );
        out["tagsPending"] = json!(tag_field && self.links.is_none());
        out["tagSuggestions"] = json!(
            self.links
                .iter()
                .flatten()
                .filter(|row| row.tag_count.is_some())
                .map(
                    |row| json!({"text":row.text,"label":row.label,"selected":row.selected,
                    "noteCount":row.tag_count,"draftCount":row.tag_draft_count,"canvasCount":row.tag_canvas_count,"canvasDraftCount":row.tag_canvas_draft_count,"excluded":row.excluded})
                )
                .collect::<Vec<_>>()
        );
        out["linkSuggestions"] = json!(
            self.links
                .iter()
                .flatten()
                .filter(|row| row.tag_count.is_none() && row.value_count.is_none())
                .map(|row| json!({"path":row.path,"text":row.text,"label":row.label,"selected":row.selected,"targetRevision":row.revision,"draftAlias":row.link_target.as_ref().is_some_and(|c|c.draft_alias()),"draftFragment":row.link_target.as_ref().is_some_and(|c|c.draft_fragment()),"baseView":row.base_view.then_some(&row.label)}))
                .collect::<Vec<_>>()
        );
        if self.current && matches!(op, Op::Add(_)) {
            out["namesPending"] = json!(self.name_coverage.is_none());
            out["namesUnavailable"] = json!(self.name_coverage == Some(Err(())));
            out["namesSkipped"] = json!(self.name_coverage.and_then(Result::ok));
        }
        out["suggestions"] = json!(
            self.suggestions
                .iter()
                .map(|(name, format)| json!({"name":name,"format":format,"selected":self.selected_name.as_ref()==Some(name)}))
                .collect::<Vec<_>>()
        );
        out["calendar"]=json!(calendar.as_ref().map(|m|json!({
            "first":m.first.to_string(),"today":today,"offsetMonday":m.offset,"days":days,
            "previous":adjacent(-1),"next":adjacent(1),
            "selected":value.as_deref().and_then(|s|s.split('T').next()).filter(|date|days.iter().any(|d|d==date))
        })));
        out["clock"] = json!(clock);
        out["boolean"] = json!(boolean);
        let reading = tool == "desktop_property_form";
        let offset = a["offset"].as_u64().unwrap_or_default() as usize;
        let stamp =
            digest_hex(&json!([format!("{:?}", self.identity), a["view"], &out]).to_string());
        if reading && offset > 0 {
            let pending = pages
                .large
                .as_mut()
                .filter(|p| p.stamp == stamp && a["token"] == p.token)
                .ok_or(STALE)?;
            return pending.read(self, offset);
        }
        // Preview the same YAML prefix as the GUI. A new frontmatter block is
        // inserted at byte zero without including note body text in the reply.
        let prefix = yaml_prefix(self.snapshot);
        let preview = self
            .draft
            .patch(&prefix, op, key, text)
            .map(|(span, replacement)| preview_yaml(&prefix, span, &replacement));
        match &preview {
            Ok((before, after)) => {
                out["before"] = json!(before);
                out["after"] = json!(after);
            }
            Err(error) => out["validationError"] = json!(error),
        }
        let raw = out.to_string();
        let token = digest_hex(&format!("{stamp}:{}", digest_hex(&raw)));
        let review = (self.current && preview.is_ok())
            .then(|| digest_hex(&format!("property-apply:{token}")));
        let large = raw.len() > 60 * 1024;
        if reading {
            if a.get("token").is_some_and(|v| v != &token) {
                return Err(STALE);
            }
            if large {
                let pending = pages.large.insert(Pending {
                    stamp,
                    token,
                    raw,
                    review,
                    next: 0,
                });
                return pending.read(self, 0);
            }
            out["token"] = json!(token);
            out["review"] = json!(review);
            return Ok(Command::Read(out));
        }
        if a["token"] != token || a["path"] != self.path || a["revision"] != self.revision {
            return Err(STALE);
        }
        let operation = a["operation"].as_str().ok_or(INVALID)?;
        check_parameters(
            a,
            match operation {
                "chooseLink" | "selectLink" => &["view", "text", "destination"],
                "setName"
                | "setValue"
                | "chooseSuggestion"
                | "selectSuggestion"
                | "chooseTag"
                | "selectTag"
                | "chooseValueSuggestion"
                | "selectValueSuggestion" => &["view", "text"],
                "replaceValueRange" | "replaceNameRange" => &["view", "text", "start", "end"],
                "selectValue" | "selectName" => &["view", "start", "end", "reversed"],
                "undoInput" | "redoInput" => &["view", "field"],
                "unstageValue" | "editStagedValue" => &["view", "index"],
                "moveStagedValue" => &["view", "index", "to"],
                "chooseDay" => &["view", "date"],
                "stepTime" => &["view", "minutes"],
                "check" => &["view", "enabled"],
                "format" => &["view", "format"],
                "apply" => &["view", "review"],
                _ => &["view"],
            },
        )?;
        if operation == "cancel" {
            return Ok(Command::Cancel);
        }
        if large
            && !pages
                .large
                .as_ref()
                .is_some_and(|p| p.token == token && p.next == p.raw.len())
        {
            return Err(
                "Finish reading desktop_property_form using token and nextOffset before changing the form",
            );
        }
        if !self.inline && operation == "copyPending" {
            let pending = self
                .draft
                .editing
                .as_ref()
                .map(|edit| &edit.pending)
                .filter(|text| !text.is_empty())
                .ok_or(INVALID)?;
            return Ok(Command::Copy(pending.clone()));
        }
        if !self.inline && operation == "copyStaged" {
            return Ok(Command::Copy(self.draft.copy_text().ok_or(INVALID)?));
        }
        if !self.inline && matches!(operation, "copyName" | "copyValue") {
            let text = if operation == "copyName" { name } else { value };
            return Ok(Command::Copy(
                text.filter(|s| !s.is_empty()).ok_or(INVALID)?,
            ));
        }
        if !self.current {
            return Err(STALE);
        }
        let content = || {
            a["text"]
                .as_str()
                .filter(|s| s.len() <= 32000 && !s.chars().any(char::is_control))
                .map(str::to_owned)
                .ok_or(INVALID)
        };
        match operation {
            "today" => Ok(Command::Date(DatePick::Day(today.ok_or(INVALID)?))),
            "undoInput" | "redoInput" => {
                let input = match a["field"].as_str() {
                    Some("name") => self.name,
                    Some("value") => self.value,
                    _ => None,
                }
                .ok_or(INVALID)?;
                Ok(Command::History(input.clone(), operation == "undoInput"))
            }
            "stageValue" if can_stage => Ok(Command::Stage(DraftAction::Stage)),
            "cancelStagedEdit" if list && self.draft.editing.is_some() => {
                Ok(Command::Stage(DraftAction::CancelEdit))
            }
            "unstageValue" | "editStagedValue" | "moveStagedValue" if list => {
                let index = |field: &str| {
                    a[field]
                        .as_u64()
                        .and_then(|i| usize::try_from(i).ok())
                        .filter(|&i| i < self.draft.items.len())
                        .ok_or(INVALID)
                };
                let from = index("index")?;
                let editing = self.draft.editing.as_ref().map(|e| e.index);
                let action = match operation {
                    "editStagedValue" if editing.is_none() => DraftAction::Edit(from),
                    "unstageValue" if editing != Some(from) => DraftAction::Remove(from),
                    "moveStagedValue" => {
                        let to = index("to")?;
                        if to == from {
                            return Err(INVALID);
                        }
                        DraftAction::Move(from, to)
                    }
                    _ => return Err(INVALID),
                };
                Ok(Command::Stage(action))
            }
            "expand" if self.inline => Ok(Command::Expand),
            "clearValueSuggestion"
                if ordinary && self.links.iter().flatten().any(|r| r.selected) =>
            {
                Ok(Command::HighlightLink(None))
            }
            "selectValueSuggestion" | "chooseValueSuggestion"
                if ordinary && self.value.is_some() =>
            {
                let text = content()?;
                if !self
                    .links
                    .iter()
                    .flatten()
                    .any(|r| r.value_count.is_some() && r.text == text)
                {
                    return Err(STALE);
                }
                if operation == "selectValueSuggestion" {
                    Ok(Command::HighlightLink(Some(text)))
                } else {
                    Ok(Command::Value(text))
                }
            }
            "clearLink" | "clearTag"
                if !ordinary
                    && tag_field == (operation == "clearTag")
                    && self.links.iter().flatten().any(|r| r.selected) =>
            {
                Ok(Command::HighlightLink(None))
            }
            "selectTag" | "chooseTag" if tag_field && self.value.is_some() => {
                let text = content()?;
                if !self
                    .links
                    .iter()
                    .flatten()
                    .any(|r| r.tag_count.is_some() && r.text == text)
                {
                    return Err(STALE);
                }
                if operation == "selectTag" {
                    Ok(Command::HighlightLink(Some(text)))
                } else {
                    Ok(Command::Value(text))
                }
            }
            "chooseLink" | "selectLink"
                if !ordinary && !tag_field && self.current && self.value.is_some() =>
            {
                let text = content()?;
                if !self.links.iter().flatten().any(|row| {
                    row.text == text && a["destination"].as_str() == Some(row.path.as_str())
                }) {
                    return Err(STALE);
                }
                if operation == "selectLink" {
                    Ok(Command::HighlightLink(Some(text)))
                } else {
                    Ok(Command::Value(text))
                }
            }
            "clearSuggestion" if visible && matches!(op, Op::Add(_)) => {
                Ok(Command::HighlightName(None))
            }
            "chooseSuggestion" | "selectSuggestion" if visible && matches!(op, Op::Add(_)) => {
                let text = content()?;
                if !self.suggestions.iter().any(|(n, _)| n == &text) {
                    return Err(INVALID);
                }
                if operation == "selectSuggestion" {
                    Ok(Command::HighlightName(Some(text)))
                } else {
                    Ok(Command::Name(text))
                }
            }
            "check" if boolean => Ok(Command::Value(
                a["enabled"].as_bool().ok_or(INVALID)?.to_string(),
            )),
            "previousMonth" | "nextMonth" => Ok(Command::Date(DatePick::Month(
                adjacent(if operation == "previousMonth" { -1 } else { 1 }).ok_or(INVALID)?,
            ))),
            "chooseDay" => Ok(Command::Date(DatePick::Day(
                days.into_iter().find(|d| a["date"] == *d).ok_or(INVALID)?,
            ))),
            "stepTime" if clock => {
                let minutes = a["minutes"]
                    .as_i64()
                    .filter(|n| matches!(n, -60 | -1 | 0 | 1 | 60))
                    .ok_or(INVALID)?;
                Ok(Command::Date(DatePick::Step(minutes as i32)))
            }
            "setName" if self.name.is_some() => Ok(Command::Name(content()?)),
            "setValue" if self.value.is_some() => Ok(Command::Value(content()?)),
            "replaceValueRange" | "replaceNameRange" | "selectValue" | "selectName" => {
                let is_name = matches!(operation, "replaceNameRange" | "selectName");
                let (input, previous) = if is_name {
                    (self.name, name)
                } else {
                    (self.value, value)
                };
                let start = a["start"].as_u64().ok_or(INVALID)? as usize;
                let end = a["end"].as_u64().ok_or(INVALID)? as usize;
                let replacement = matches!(operation, "replaceNameRange" | "replaceValueRange")
                    .then(content)
                    .transpose()?;
                Ok(Command::Input(InputChange::checked(
                    input.ok_or(INVALID)?,
                    previous.ok_or(INVALID)?,
                    start..end,
                    a["reversed"] == true,
                    replacement,
                )?))
            }
            "format" if format.is_some() && self.draft.items.is_empty() => Ok(Command::Format(
                serde_json::from_value(a["format"].clone()).map_err(|_| INVALID)?,
            )),
            "previewRemoval" if self.removable => Ok(Command::Remove),
            "apply" if review.is_some() && a["review"].as_str() == review.as_deref() => {
                Ok(Command::Apply)
            }
            _ => Err(INVALID),
        }
    }
}

impl Desk {
    pub(crate) fn property_form_mcp(
        &mut self,
        pages: &mut Pages,
        tool: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if self.jump_busy(cx) || cx.has_active_drag() {
            return Err("Finish current operation first");
        }
        self.sync_property_completion(cx);
        let p = self.picker.as_ref().ok_or(CLOSED)?;
        let picker::Mode::Property(edit) = &p.mode else {
            return Err(CLOSED);
        };
        if p.input.read(cx).is_composing()
            || edit
                .extra
                .as_ref()
                .is_some_and(|q| q.read(cx).is_composing())
        {
            return Err("Finish field input first");
        }
        let op = if edit.confirm {
            edit.removal.ok_or(CLOSED)?
        } else {
            edit.op
        };
        let current = self.tabs.get(self.active).is_some_and(|t| {
            self.workspace.properties
                && edit.current(t, cx)
                && !t.opening
                && t.e.read(cx).is_editable()
                && !t.e.read(cx).is_composing()
        });
        let state = State {
            path: &edit.path,
            revision: if current {
                &self.tabs[self.active].n.rev
            } else {
                &edit.revision
            },
            snapshot: &edit.snapshot,
            key: &edit.key,
            action: op,
            draft: &edit.draft,
            name: matches!(op, Op::Add(_) | Op::Rename).then_some(&p.input),
            value: match op {
                Op::Add(_) => edit.extra.as_ref(),
                Op::Value(_) | Op::Append => Some(&p.input),
                _ => None,
            },
            identity: p.input.entity_id(),
            current,
            error: (!p.error.is_empty()).then_some(p.error.as_str()),
            manual: edit.manual_type,
            inline: edit.inline,
            boolean: edit.boolean,
            datetime: edit.datetime,
            month: edit.month.clone(),
            value_info: edit.completion.value_info(),
            links: if current
                && matches!(
                    op,
                    Op::Add(Format::Text | Format::List) | Op::Value(_) | Op::Append
                ) {
                edit.completion
                    .choices(self, edit.extra.as_ref().unwrap_or(&p.input), cx)
            } else {
                Some(vec![])
            },
            selected_name: edit.completion.selected_name(&p.input, cx),
            name_coverage: self.sidebar.catalog.name_coverage(&self.v),
            suggestions: if current && matches!(op, Op::Add(_)) {
                self.property_options(&p.input.read(cx).value(), &edit.existing)
            } else {
                vec![]
            },
            removable: !edit.confirm
                && edit.removal.is_some()
                && edit.op == edit.initial_op
                && p.input.read(cx).value().as_ref() == edit.value,
        };
        let command = pages.command(&state, tool, a, cx)?;
        if let Command::Value(text) = &command
            && matches!(
                a["operation"].as_str(),
                Some("chooseLink" | "chooseTag" | "chooseValueSuggestion")
            )
            && !edit
                .completion
                .accepts(self, edit.extra.as_ref().unwrap_or(&p.input), text, cx)
        {
            cx.notify();
            return Err(STALE);
        }
        let p = self.picker.as_mut().ok_or(CLOSED)?;
        let picker::Mode::Property(edit) = &mut p.mode else {
            return Err(CLOSED);
        };
        match command {
            Command::Read(data) => return Ok(data),
            Command::Input(change) => return change.run(w, cx),
            Command::History(input, undo) => {
                return crate::properties::form_mcp::history(input, undo, w, cx);
            }
            Command::Cancel => {
                self.cancel_property_edit(w, cx);
                return Ok(json!({"state":"cancelled"}));
            }
            Command::Apply => {
                let deleting = edit.confirm;
                if let Err(message) = self.patch_property(deleting, w, cx) {
                    if let Some(p) = &mut self.picker {
                        p.error = message.clone();
                    }
                    cx.notify();
                    return Ok(json!({"state":"error","error":message}));
                }
                cx.notify();
                return Ok(json!({"state":"applied"}));
            }
            Command::Remove => self.delete_property(w, cx),
            Command::Stage(action) => self.stage_property(action, w, cx),
            Command::Name(name) => self.set_property_name(name, w, cx),
            Command::Copy(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                return Ok(json!({"state":"copied"}));
            }
            Command::Expand => {
                edit.inline = false;
                p.input.update(cx, |v, cx| v.focus(w, cx));
            }
            Command::Date(pick) => {
                let step = matches!(pick, DatePick::Step(_));
                self.pick_property_date(pick, w, cx);
                if step && let Some(p) = self.picker.as_ref().filter(|p| !p.error.is_empty()) {
                    return Ok(json!({"state":"error","error":p.error}));
                }
            }
            Command::HighlightName(name) => edit.completion.highlight_name(&p.input, name, cx),
            Command::HighlightLink(text) => edit.completion.highlight(text.as_deref()),
            Command::Value(value) => self.choose_property_value(&value, w, cx),
            Command::Format(kind) => {
                p.error.clear();
                edit.manual_type = true;
                if matches!(op, Op::Add(_)) {
                    edit.set_add_type(kind, cx)
                } else {
                    edit.op = Op::Convert(kind);
                    let prefix = yaml_prefix(&edit.snapshot);
                    edit.preview = yaml::change(&prefix, edit.op, &edit.key, "")
                        .ok()
                        .map(|(span, replacement)| preview_yaml(&prefix, span, &replacement));
                }
            }
        }
        cx.notify();
        Ok(json!({"state":"updated"}))
    }
}
