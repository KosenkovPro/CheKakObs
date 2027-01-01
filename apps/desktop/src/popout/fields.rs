type FieldPreview = (Op, vault::Result<(String, String)>);

use super::*;
use crate::properties::reorder;
mod form_mcp;
mod list_mcp;
mod list_navigation;
mod main_list;
use crate::properties::{
    DraftAction, TYPES, preview_yaml, removal_action, removal_label, replace_property_token,
};
use gpui_component::input::Rope;
use std::rc::Rc;
use vault::properties::{self as yaml, Action as Op, Format};

fn next_identity() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub(crate) struct Snapshot {
    identity: u64,
    pub(super) id: EntityId,
    path: String,
    revision: String,
    pub(super) text: Rope,
    pub(super) fields: vault::Result<Vec<yaml::Field>>,
    rail: Option<Arc<()>>,
    pub(super) reading: bool,
}
use crate::properties::{copy_field_input, parse_fields, yaml_prefix};
impl Snapshot {
    fn capture(t: &Tab, cx: &App) -> Rc<Self> {
        Self::capture_mode(t, t.reading, cx)
    }
    fn capture_mode(t: &Tab, reading: bool, cx: &App) -> Rc<Self> {
        let editor = t.e.read(cx);

        Rc::new(Snapshot {
            reading,
            identity: next_identity(),
            id: t.e.entity_id(),
            path: t.n.path.clone(),
            revision: t.n.rev.clone(),
            text: editor.text().clone(),
            fields: parse_fields(editor.text()),
            rail: None,
        })
    }

    pub(super) fn from_rail(
        id: EntityId,
        path: String,
        revision: String,
        text: Rope,
        token: Arc<()>,
        fields: vault::Result<Vec<yaml::Field>>,
    ) -> Rc<Self> {
        Rc::new(Self {
            identity: next_identity(),
            id,
            path,
            revision,
            text,
            fields,
            rail: Some(token),
            reading: false,
        })
    }
    fn valid_origin(&self, d: &Desk, h: AnyWindowHandle, cx: &App) -> bool {
        self.rail.as_ref().is_none_or(|token| {
            d.rail_source(h, token, cx)
                .is_some_and(|t| self.current(t, cx) && t.in_window(h))
                && palette::Target::current(d, h) == Some(palette::Target::Editor(self.id))
        })
    }
    fn current(&self, t: &Tab, cx: &App) -> bool {
        t.e.entity_id() == self.id
            && t.n.path == self.path
            && t.property_snapshot(&self.revision, &self.text, t.e.read(cx).text())
    }
}

pub(crate) struct Sheet {
    serial: u64,
    cursor: Option<(usize, usize)>,
    scroll: ScrollHandle,
    pub(super) source: Rc<Snapshot>,
    focus: FocusHandle,
    edit: Option<Form>,
    error: Option<String>,
}
struct Form {
    draft: crate::properties::ListDraft,
    _names: Option<Arc<()>>,
    existing: std::collections::HashSet<String>,
    completion: crate::properties::completion::Completion,
    key: String,
    initial: String,
    initial_action: Op,
    manual_type: bool,
    action: Op,
    name: Entity<InputState>,
    value: Entity<InputState>,
    kind: Option<Format>,
    month: Option<String>,
    preview: std::cell::RefCell<Option<FieldPreview>>,
}
fn preview_only(op: Op) -> bool {
    op.is_move() || matches!(op, Op::Delete | Op::RemoveItem(_) | Op::Convert(_))
}

impl Form {
    // Keep the list format for removal and use the selected scalar for input controls.
    fn input_kind(&self, source: &Snapshot) -> Option<Format> {
        match self.action {
            Op::Add(kind) => Some(kind),
            Op::Value(i) if self.kind == Some(Format::List) => {
                let field = source
                    .fields
                    .as_ref()
                    .ok()?
                    .iter()
                    .find(|f| f.key == self.key)?;
                Some(match field.values.get(i)?.kind {
                    yaml::Kind::Boolean => Format::Boolean,
                    yaml::Kind::Date => Format::Date,
                    yaml::Kind::DateTime => Format::DateTime,
                    yaml::Kind::Number => Format::Number,
                    yaml::Kind::Text => Format::Text,
                })
            }
            _ => self.kind,
        }
    }

    fn pending(&self, cx: &App) -> bool {
        self.composing(cx)
            || self.name.read(cx).value().as_ref() != self.key
            || self.value.read(cx).value().as_ref() != self.initial
            || !self.draft.items.is_empty()
            || self.action != self.initial_action
    }

    // Operations without editable inputs have a preview that depends only
    // on the immutable form snapshot and the chosen operation.
    fn preview(&self, source: &Snapshot, cx: &App) -> vault::Result<(String, String)> {
        let mut cached = self.preview.borrow_mut();
        if let Some((action, result)) = &*cached
            && *action == self.action
        {
            return result.clone();
        }
        let text = yaml_prefix(&source.text);
        let result = self
            .patch(&text, cx)
            .map(|(span, token)| preview_yaml(&text, span, &token));
        *cached = Some((self.action, result.clone()));
        result
    }
    fn composing(&self, cx: &App) -> bool {
        self.name.read(cx).is_composing() || self.value.read(cx).is_composing()
    }
    fn patch(&self, text: &str, cx: &App) -> vault::Result<(std::ops::Range<usize>, String)> {
        let name = self.name.read(cx).value();
        let value = self.value.read(cx).value();
        match self.action {
            Op::Add(_) => self.draft.patch(text, self.action, &name, &value),
            Op::Rename => yaml::change(text, self.action, &self.key, &name),
            _ => self.draft.patch(text, self.action, &self.key, &value),
        }
    }
}

#[derive(Clone)]
enum Pick {
    List,
    Follow(yaml::PropertyLink, Modifiers),
    Web(String),
    SearchTag(String, bool),
    SearchProperty(String),
    Edit(String, Op),
    Source,
}

impl Pick {
    fn clicked(&self, src: &Snapshot, m: Modifiers) -> Option<Self> {
        if m.control || m.platform {
            let item = match self {
                Pick::Edit(_, Op::Rename) => None,
                Pick::Edit(_, Op::Value(i)) => Some(*i),
                _ => return Some(self.clone()),
            };
            let Pick::Edit(key, _) = self else {
                return None;
            };
            let field = src.fields.as_ref().ok()?.iter().find(|f| f.key == *key)?;
            return field.search_query(item).map(Pick::SearchProperty);
        }
        Some(self.clone())
    }
}

impl Popout {
    pub(super) fn sync_field_completion(&self, parent: &Entity<Desk>, cx: &mut Context<Self>) {
        if let Some(sheet) = &self.field_sheet
            && let Some(f) = &sheet.edit
            && matches!(
                f.action,
                Op::Add(Format::Text | Format::List) | Op::Value(_) | Op::Append
            )
        {
            let d = parent.read(cx);
            let (vault, format, excluded) = (
                d.v.clone(),
                d.workspace.links,
                d.workspace.search.excluded.clone(),
            );
            let cache = d.wiki.cache.clone();
            let catalog = d.sidebar.catalog.names(&vault).cloned();
            let pending = d.sidebar.catalog.name_coverage(&vault).is_none();
            f.completion.sync(
                vault,
                format,
                excluded,
                &sheet.source.path,
                &sheet.source.text,
                &f.key,
                matches!(f.action, Op::Add(_)).then_some(&f.name),
                cache,
                |query, cx| {
                    parent
                        .read(cx)
                        .wiki_link_drafts(query, &sheet.source.path, cx)
                },
                &f.draft,
                f._names.is_some(),
                catalog,
                pending,
                &f.value,
                cx,
            );
        }
    }

    pub(crate) fn blank_composing(&self, cx: &App) -> bool {
        self.blank.input.read(cx).is_composing()
    }

    pub(crate) fn pending_field_path(&self, cx: &App) -> Option<&str> {
        let sheet = self.field_sheet.as_ref()?;
        sheet
            .edit
            .as_ref()?
            .pending(cx)
            .then_some(sheet.source.path.as_str())
    }

    pub(super) fn retain_field_input(&mut self, cx: &App) {
        if !self
            .field_sheet
            .as_ref()
            .and_then(|s| s.edit.as_ref())
            .is_some_and(|f| f.pending(cx))
        {
            self.field_sheet = None;
        }
    }

    pub(super) fn guard_field_close(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(sheet) = self.field_sheet.as_mut() else {
            return true;
        };
        let Some(form) = &sheet.edit else { return true };
        if !form.pending(cx) {
            return true;
        }
        sheet.error =
            Some("Сохраните изменения свойства или отмените редактирование перед закрытием".into());
        cx.notify();
        false
    }

    fn field_snapshot(&self, t: &Tab, cx: &App) -> Rc<Snapshot> {
        let mut cache = self.field_cache.borrow_mut();
        let reading = self.readers.contains_key(&t.e.entity_id());
        if let Some(s) = &*cache
            && s.reading == reading
            && s.current(t, cx)
        {
            return s.clone();
        }
        let source = Snapshot::capture_mode(t, reading, cx);
        *cache = Some(source.clone());
        source
    }

    pub(super) fn check_reading_field(
        &mut self,
        id: EntityId,
        key: String,
        item: usize,
        checked: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.field_sheet.is_some() {
            return;
        }
        self.edit_reading_field(id, key, Op::Value(item), w, cx);
        self.toggle_field_value(item, checked, w, cx);
    }

    fn toggle_field_value(
        &mut self,
        item: usize,
        checked: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(sheet) = &self.field_sheet
            && let Some(form) = &sheet.edit
            && sheet
                .source
                .fields
                .as_ref()
                .ok()
                .and_then(|fs| fs.iter().find(|f| f.key == form.key && !f.read_only))
                .and_then(|f| f.values.get(item))
                .is_some_and(|v| v.kind == yaml::Kind::Boolean && v.text == checked.to_string())
            && form.value.read(cx).value().as_ref() == checked.to_string()
        {
            self.choose_field_value(if checked { "false" } else { "true" }, w, cx);
            self.save_field(w, cx);
        }
    }

    pub(super) fn edit_reading_field(
        &mut self,
        id: EntityId,
        key: String,
        op: Op,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(Some(src)) = self.desk.read_with(cx, |d, cx| {
            let t = d.window_tab(w.window_handle())?;
            if t.e.entity_id() != id
                || t.conflict.is_some()
                || !t.e.read(cx).is_editable()
                || !self.readers.get(&id)?.current_for(t, cx)
            {
                return None;
            }
            let src = Snapshot::capture_mode(t, true, cx);
            let fields = src.fields.as_ref().ok()?;
            if !matches!(op, Op::Add(_)) && !fields.iter().any(|f| f.key == key && !f.read_only) {
                return None;
            }
            Some(src)
        }) else {
            return;
        };
        self.pick_field(src, Pick::Edit(key, op), w, cx);
    }

    pub(super) fn resume_linked_property(
        &mut self,
        jump: crate::properties::mirror::Jump,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blank.active.is_some() || !self.can_transfer(cx) {
            return;
        }
        let Ok(Some((source, key, op))) = self.desk.read_with(cx, |d, cx| {
            let t = d.window_tab(w.window_handle())?;
            if self.id != Some(t.e.entity_id())
                || self.readers.contains_key(&t.e.entity_id())
                || !d.workspace.properties
                || d.mcp_dialog_open()
                || d.jump_busy(cx)
            {
                return None;
            }
            let (key, op) = jump.writer_edit(t, cx)?;
            Some((Snapshot::capture_mode(t, false, cx), key, op))
        }) else {
            return;
        };
        self.pick_field(source, Pick::Edit(key, op), w, cx);
    }

    pub(super) fn edit_rail_property(
        &mut self,
        src: Rc<Snapshot>,
        key: String,
        op: Op,
        check: Option<bool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.id.is_some_and(|id| self.readers.contains_key(&id))
            || self.field_sheet.is_some()
            || self.blank.quick.is_some()
            || self.palette.is_some()
            || self.link_choice.is_some()
            || self.picture.is_some()
            || self.search.input.read(cx).is_composing()
        {
            return;
        }
        let Ok(true) = self.desk.read_with(cx, |d, cx| {
            let h = w.window_handle();
            src.valid_origin(d, h, cx)
                && !d.jump_busy(cx)
                && d.rename.is_none()
                && d.picker.is_none()
                && d.deleting.is_none()
                && !d.window_slides.contains_key(&h.window_id())
                && d.window_tab(h).is_some_and(|t| {
                    t.conflict.is_none() && !t.opening && t.e.read(cx).is_editable()
                })
        }) else {
            return;
        };
        self.pick_field(src, Pick::Edit(key, op), w, cx);
        if let (Op::Value(item), Some(on)) = (op, check) {
            self.toggle_field_value(item, on, w, cx);
        }
    }

    fn pick_field(
        &mut self,
        source: Rc<Snapshot>,
        pick: Pick,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.guard_field_close(cx) {
            return;
        }
        let Some(desk) = self.desk.upgrade() else {
            return;
        };
        let d = desk.read(cx);
        let Some(t) = d.window_tab(w.window_handle()) else {
            return;
        };
        if !d.workspace.properties
            || !source.current(t, cx)
            || !source.valid_origin(d, w.window_handle(), cx)
            || t.e.read(cx).is_composing()
            || self.id != Some(source.id)
            || self.blank.active.is_some()
            || self.readers.contains_key(&source.id) != source.reading
        {
            self.field_sheet = None;
            self.format_error = Some("Заметка изменилась. Откройте свойства ещё раз".into());
            self.resume_editor = true;
            cx.notify();
            return;
        }
        let editor = t.e.clone();
        let lang = d.appearance.language;
        let focus = cx.focus_handle();
        let edit = match pick {
            Pick::SearchProperty(query) => {
                if !d.workspace.search_enabled
                    || t.opening
                    || t.conflict.is_some()
                    || d.jump_busy(cx)
                {
                    return;
                }
                let previous = self.field_sheet.take();
                if !self.try_property_or_tag_search("", false, Some(query), w, cx) {
                    self.field_sheet = previous;
                }
                cx.notify();
                return;
            }
            Pick::SearchTag(name, toggle) => {
                if !d.workspace.search_enabled
                    || t.opening
                    || t.conflict.is_some()
                    || d.jump_busy(cx)
                {
                    return;
                }
                let previous = self.field_sheet.take();
                if !self.try_search_tag(&name, toggle, w, cx) {
                    self.field_sheet = previous;
                }
                cx.notify();
                return;
            }
            Pick::Web(url) => {
                if !d.workspace.web || t.opening || t.conflict.is_some() || d.jump_busy(cx) {
                    return;
                }
                self.field_sheet = None;
                self.route_link(Cmd::Link(source.path.clone(), url), w, cx);
                cx.notify();
                return;
            }
            Pick::Follow(link, modifiers) => {
                if !d
                    .v
                    .journal_link_current(&d.workspace.journal, &source.path, &link)
                    || t.opening
                    || t.conflict.is_some()
                    || d.jump_busy(cx)
                {
                    return;
                }
                self.field_sheet = None;
                self.route_link(
                    Cmd::property_link(source.path.clone(), link, modifiers),
                    w,
                    cx,
                );
                cx.notify();
                return;
            }
            Pick::Source => {
                self.field_sheet = None;
                if source.reading {
                    self.readers.remove(&source.id);
                    self.reader_find = None;
                }
                editor.update(cx, |e, cx| {
                    e.set_folded(0, false, cx);
                    e.set_cursor_position(gpui_component::input::Position::new(0, 0), w, cx);
                    e.focus(w, cx);
                });
                cx.notify();
                return;
            }
            Pick::List => {
                focus.focus(w, cx);
                None
            }
            Pick::Edit(key, action) => {
                if source.fields.as_ref().is_ok_and(|fs| {
                    !matches!(action, Op::Add(_))
                        && yaml::values_only(fs)
                        && !fs
                            .iter()
                            .any(|f| f.key == key && f.allows_nested_edit(action))
                }) {
                    return;
                }
                let current = source
                    .fields
                    .as_ref()
                    .ok()
                    .and_then(|fs| fs.iter().find(|f| f.key == key));
                let names = (matches!(action, Op::Add(_))
                    || current.is_some_and(|field| field.suggests_values(action)))
                .then(|| d.sidebar.catalog.keep_names());
                let initial = match action {
                    Op::Value(i) => current
                        .and_then(|f| f.values.get(i))
                        .map(|v| v.text.clone())
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                let month = initial
                    .split('T')
                    .next()
                    .filter(|s| yaml::month(s, 0).is_some())
                    .map(str::to_owned);
                let name = cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder(lang.text("Название", "Name"))
                        .default_value(key.clone())
                });
                let value = cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder(lang.text("Значение", "Value"))
                        .default_value(initial.clone())
                });
                if matches!(action, Op::Add(_)) {
                    cx.subscribe(
                        &name,
                        |p, input, event: &gpui_component::input::InputEvent, cx| {
                            if matches!(event, gpui_component::input::InputEvent::Change)
                                && let Some(desk) = p.desk.upgrade()
                                && let Some(sheet) = &mut p.field_sheet
                                && let Some(form) = &mut sheet.edit
                                && form.name == input
                                && !form.manual_type
                            {
                                let name = input.read(cx).value();
                                let d = desk.read(cx);
                                let kind = d
                                    .sidebar
                                    .catalog
                                    .new_type(&d.v, &d.workspace, &name)
                                    .unwrap_or(Format::Text);
                                form.action = Op::Add(kind);
                                sheet.error = None;
                                cx.notify();
                            }
                        },
                    )
                    .detach();
                }
                match action {
                    Op::Add(_) | Op::Rename => name.update(cx, |v, cx| v.focus(w, cx)),
                    op if preview_only(op) => focus.focus(w, cx),
                    _ => value.update(cx, |v, cx| v.focus(w, cx)),
                }
                Some(Form {
                    draft: crate::properties::ListDraft {
                        append: current.is_some_and(|f| f.list),
                        ..Default::default()
                    },
                    _names: names,
                    existing: if matches!(action, Op::Add(_)) {
                        source
                            .fields
                            .iter()
                            .flatten()
                            .map(|f| f.key.to_lowercase())
                            .collect()
                    } else {
                        Default::default()
                    },
                    completion: Default::default(),
                    preview: Default::default(),
                    initial,
                    initial_action: action,
                    manual_type: false,
                    key,
                    action,
                    name,
                    value,
                    kind: current.and_then(|f| f.format()),
                    month,
                })
            }
        };
        if edit.as_ref().is_some_and(|f| f._names.is_some()) {
            cx.defer(move |cx| desk.update(cx, |_, cx| cx.notify()));
        }
        self.field_sheet = Some(Sheet {
            cursor: None,
            scroll: ScrollHandle::default(),
            serial: next_identity(),
            source,
            focus,
            edit,
            error: None,
        });
        self.format_error = None;
        cx.notify();
    }

    fn dismiss_fields(&mut self, cx: &mut Context<Self>) {
        if self
            .field_sheet
            .as_ref()
            .and_then(|s| s.edit.as_ref())
            .is_some_and(|f| f.composing(cx))
        {
            return;
        }
        self.field_sheet = None;
        self.resume_editor = true;
        cx.notify();
    }

    fn stage_field(&mut self, action: DraftAction, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = &mut self.field_sheet else {
            return;
        };
        let Some(f) = &mut sheet.edit else { return };
        if f.composing(cx) {
            return;
        }
        if f.draft.update(f.action, &f.value, action, w, cx) {
            if matches!(f.action, Op::Add(_)) {
                f.manual_type = true;
            }
            sheet.error = None;
        } else {
            sheet.error = Some("Проверьте значение и размер списка".into());
        }
        cx.notify();
    }

    fn choose_field_link(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = &self.field_sheet else {
            return;
        };
        let Some(f) = &sheet.edit else { return };
        if self
            .desk
            .read_with(cx, |d, cx| {
                d.window_tab(w.window_handle())
                    .is_some_and(|t| sheet.source.current(t, cx))
                    && f.completion.accepts(d, &f.value, text, cx)
            })
            .unwrap_or(false)
        {
            self.choose_field_value(text, w, cx);
        } else {
            cx.notify();
        }
    }

    fn choose_field_value(&mut self, choice: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = &mut self.field_sheet else {
            return;
        };
        let Some(form) = &mut sheet.edit else { return };
        if form.composing(cx) {
            return;
        }
        form.value.update(cx, |v, cx| {
            v.replace_all(choice.to_owned(), w, cx);
            v.focus(w, cx);
        });
        sheet.error = None;
        cx.notify();
    }
    fn set_field_name(&mut self, name: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = &mut self.field_sheet else {
            return;
        };
        let Some(form) = &mut sheet.edit else { return };
        if form.composing(cx) || !matches!(form.action, Op::Add(_) | Op::Rename) {
            return;
        }
        if !form.manual_type
            && matches!(form.action, Op::Add(_))
            && let Some(desk) = self.desk.upgrade()
        {
            let d = desk.read(cx);
            form.action = Op::Add(
                d.sidebar
                    .catalog
                    .new_type(&d.v, &d.workspace, &name)
                    .unwrap_or(Format::Text),
            );
        }
        form.completion.highlight_name(&form.name, None, cx);
        form.name.update(cx, |v, cx| v.replace_all(name, w, cx));
        sheet.error = None;
        cx.notify();
    }
    fn pick_field_date(
        &mut self,
        choice: crate::properties::DatePick,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sheet) = &mut self.field_sheet else {
            return;
        };
        let Some(f) = &mut sheet.edit else { return };
        if f.composing(cx) {
            return;
        }
        let datetime = f.input_kind(&sheet.source) == Some(Format::DateTime);
        match choice.resolve(&mut f.month, datetime, &f.value.read(cx).value()) {
            Ok(Some(value)) => {
                f.value.update(cx, |v, cx| {
                    v.replace_all(value, w, cx);
                    v.focus(w, cx);
                });
                sheet.error = None;
            }
            Ok(None) => {}
            Err(message) => sheet.error = Some(message),
        }
        cx.notify();
    }

    fn save_field(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = &self.field_sheet else {
            return;
        };
        let Some(form) = &sheet.edit else { return };
        let src = &sheet.source;
        let result = (|| -> vault::Result<()> {
            let desk = self.desk.upgrade().ok_or("Окно закрыто")?;
            if desk
                .read(cx)
                .pending_save
                .as_ref()
                .is_some_and(|p| p.contains(src.id))
                && !desk.update(cx, |d, cx| d.finish_periodic(cx))
            {
                return Err(desk.read(cx).status.clone());
            }
            let d = desk.read(cx);
            let t = d.window_tab(w.window_handle()).ok_or("Заметка закрыта")?;
            let e = t.e.read(cx);
            if !d.workspace.properties
                || d.review.is_some()
                || d.move_progress.is_some()
                || !src.current(t, cx)
                || !src.valid_origin(d, w.window_handle(), cx)
                || d.rename.is_some()
                || d.picker.is_some()
                || d.deleting.is_some()
                || d.window_slides.contains_key(&w.window_handle().window_id())
                || t.opening
                || t.conflict.is_some()
                || !e.is_editable()
                || self.id != Some(src.id)
                || self.blank.active.is_some()
                || self.readers.contains_key(&src.id) != src.reading
                || d.v.changed(&src.path, &t.n.rev)
            {
                return Err("Закройте свойства и проверьте актуальную версию заметки".into());
            }
            if e.is_composing() || form.composing(cx) {
                return Err("Завершите ввод".into());
            }
            let text = e.value();
            let (span, token) = form.patch(&text, cx)?;
            if preview_only(form.action)
                && form.preview(src, cx)? != preview_yaml(&text, span.clone(), &token)
            {
                return Err("Проверьте результат изменения ещё раз".into());
            }
            if text[span.clone()] != token {
                // Use the owning editor's normal undo and save path, including any unsaved body edits.
                let dirty = text.as_ref() != t.n.text;
                let input = t.e.clone();
                replace_property_token(&input, span, token, w, cx)?;
                desk.update(cx, |d, cx| d.persist_property(src.id, dirty, w, cx))?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => self.dismiss_fields(cx),
            Err(message) => {
                if let Some(sheet) = self.field_sheet.as_mut() {
                    sheet.error = Some(message);
                }
                cx.notify();
            }
        }
    }

    pub(super) fn field_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = &self.field_sheet else {
            return;
        };
        if sheet.edit.as_ref().is_some_and(|f| f.composing(cx)) {
            return;
        }
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        if let Some(f) = &sheet.edit
            && let Some(action) = f.draft.shortcut(f.action, &f.value, e, w, cx)
        {
            if !e.is_held {
                self.stage_field(action, w, cx);
            }
            w.prevent_default();
            cx.stop_propagation();
            return;
        }
        if let Some(f) = &sheet.edit
            && matches!(f.action, Op::Add(_))
            && let Ok(Some(choice)) = self.desk.read_with(cx, |d, cx| {
                f.completion.name_key(d, &f.existing, &f.name, e, w, cx)
            })
        {
            if let Some(name) = choice {
                self.set_field_name(name, w, cx);
            }
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some(f) = &sheet.edit
            && matches!(
                f.action,
                Op::Add(Format::Text | Format::List) | Op::Value(_) | Op::Append
            )
            && let Ok(Some(value)) = self
                .desk
                .read_with(cx, |d, cx| f.completion.key(d, &f.value, e, w, cx))
        {
            if let Some(text) = value {
                self.choose_field_link(&text, w, cx);
            }
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if key == "escape"
            && sheet
                .edit
                .as_ref()
                .is_some_and(|f| f.draft.editing.is_some())
        {
            if !e.is_held {
                self.stage_field(DraftAction::CancelEdit, w, cx);
            }
            w.prevent_default();
            cx.stop_propagation();
            return;
        }
        if sheet.edit.is_none()
            && let Some(pick) = sheet.reorder_key(e)
        {
            self.pick_field(sheet.source.clone(), pick, w, cx);
            w.prevent_default();
            cx.stop_propagation();
            return;
        }
        if sheet.edit.is_none() && key == "enter" && (m.control || m.platform) && !e.is_held {
            if let Ok(Some(pick)) = self
                .desk
                .read_with(cx, |d, _| sheet.selected_link(&d.v, &d.workspace, m))
            {
                self.pick_field(sheet.source.clone(), pick, w, cx);
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if sheet.edit.is_none()
            && !e.keystroke.modifiers.modified()
            && matches!(
                key,
                "up" | "down" | "left" | "right" | "home" | "end" | "enter"
            )
        {
            if key != "enter" || !e.is_held {
                self.navigate_fields(key, w, cx);
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        match key {
            "escape" => self.dismiss_fields(cx),
            "enter" => {
                if !e.is_held && sheet.edit.as_ref().is_some_and(|f| !preview_only(f.action)) {
                    self.save_field(w, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default();
    }

    pub(super) fn open_fields(
        &mut self,
        id: EntityId,
        add: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = self
            .desk
            .read_with(cx, |d, cx| {
                d.window_tab(w.window_handle())
                    .filter(|t| t.e.entity_id() == id)
                    .map(|t| self.field_snapshot(t, cx))
            })
            .ok()
            .flatten();
        if let Some(s) = source {
            let pick = if add && s.fields.is_ok() {
                Pick::Edit(String::new(), Op::Add(Format::Text))
            } else {
                Pick::List
            };
            self.pick_field(s, pick, w, cx);
        }
    }

    fn render_fields<T: 'static>(
        dispatch: fn(&mut T, Rc<Snapshot>, Pick, &mut Window, &mut Context<T>),
        src: Rc<Snapshot>,
        d: &Desk,
        cursor: Option<(usize, usize)>,
        cx: &Context<T>,
    ) -> Div {
        let lang = d.appearance.language;
        let hover = d.selected();
        let mut n = 0usize;
        let mut item_id = 0usize;
        let mut button = |label: String, pick: Pick| {
            n += 1;
            let source = src.clone();
            div()
                .id(("window-field", n))
                .flex_none()
                .role(Role::Button)
                .aria_label(label.clone())
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .max_w_full()
                .truncate()
                .hover(move |b| b.bg(hover))
                .child(label)
                .on_click(cx.listener(move |p, e: &ClickEvent, w, cx| {
                    cx.stop_propagation();
                    if let Some(action) = pick.clicked(&source, e.modifiers()) {
                        dispatch(p, source.clone(), action, w, cx);
                    }
                }))
        };
        let mut list = div().flex().flex_col().gap_1();
        match &src.fields {
            Err(message) => list = list.child(message.clone()),
            Ok(fields) => {
                for (index, f) in fields.iter().enumerate() {
                    let target = reorder::Target {
                        owner: src.id,
                        snapshot: &src.text,
                        field: f,
                        index,
                        accent: d.accent(),
                    };
                    let source = src.clone();
                    let drop_field =
                        move |p: &mut T,
                              key: String,
                              op: Op,
                              _: &Rope,
                              w: &mut Window,
                              cx: &mut Context<T>| {
                            dispatch(p, source.clone(), Pick::Edit(key, op), w, cx);
                        };
                    let edit = |op| Pick::Edit(f.key.clone(), op);
                    let mut row = div().flex().flex_none().items_center().gap_1();
                    if let Some(kind) = f.conversion_target(&d.workspace) {
                        let source = src.clone();
                        let pick = edit(Op::Convert(kind));
                        row = row.child(
                            d.inline_type_button(f, index)
                                .when(cursor == Some((index, 0)), |el| el.bg(hover))
                                .on_click(cx.listener(move |p, _, w, cx| {
                                    cx.stop_propagation();
                                    dispatch(p, source.clone(), pick.clone(), w, cx);
                                })),
                        );
                    }
                    {
                        row = row.child(
                            target.bind(
                                button(f.key.clone(), edit(Op::Rename))
                                    .when(cursor == Some((index, 1)), |el| el.bg(hover))
                                    .w(relative(0.28))
                                    .role(Role::Button)
                                    .aria_label(format!(
                                        "{} «{}»",
                                        lang.text("Переименовать свойство", "Rename property"),
                                        f.key
                                    ))
                                    .tooltip({
                                        let key =
                                            d.property_search_hint(f.key.clone(), &f.key, None);
                                        move |w, cx| {
                                            gpui_component::tooltip::Tooltip::new(key.clone())
                                                .build(w, cx)
                                        }
                                    })
                                    .text_xs(),
                                None,
                                cx,
                                drop_field.clone(),
                            ),
                        );
                    }
                    let mut values = div().min_w_0().flex_1().flex().flex_wrap().gap_1();
                    for (i, v) in f.values.iter().enumerate() {
                        item_id += 1;
                        let source = src.clone();
                        let pick = edit(Op::Value(i));
                        let value = {
                            let link = d.rendered_property_link(&src.path, v);
                            let web = if d.workspace.web {
                                v.web_destination()
                            } else {
                                None
                            };
                            let tag =
                                d.property_tag_button(item_id, &f.key, v)
                                    .map(|(name, button)| {
                                        let origin = src.clone();
                                        button.on_click(cx.listener(
                                            move |p, event: &ClickEvent, w, cx| {
                                                cx.stop_propagation();
                                                dispatch(
                                                    p,
                                                    origin.clone(),
                                                    Pick::SearchTag(
                                                        name.clone(),
                                                        event.modifiers().shift,
                                                    ),
                                                    w,
                                                    cx,
                                                );
                                            },
                                        ))
                                    });
                            d.inline_value_button(
                                item_id,
                                &f.key,
                                v,
                                link.as_ref(),
                                web.as_ref(),
                                tag,
                            )
                            .when_some(web, |button, (url, _)| {
                                let open = d.property_web_button(item_id, &url);
                                let origin = src.clone();
                                button.child(open.on_click(cx.listener(move |p, _, w, cx| {
                                    cx.stop_propagation();
                                    dispatch(p, origin.clone(), Pick::Web(url.clone()), w, cx);
                                })))
                            })
                            .when_some(link, |button, link| {
                                let origin = src.clone();
                                button.child(
                                    d.property_link_control(
                                        item_id,
                                        &link,
                                        v.kind == vault::properties::Kind::DateTime,
                                    )
                                    .on_click(cx.listener(
                                        move |p, event: &ClickEvent, w, cx| {
                                            cx.stop_propagation();
                                            dispatch(
                                                p,
                                                origin.clone(),
                                                Pick::Follow(link.clone(), event.modifiers()),
                                                w,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                            })
                        }
                        .when(cursor == Some((index, i + 2)), |el| el.bg(hover))
                        .on_click(cx.listener(
                            move |p, e: &ClickEvent, w, cx| {
                                cx.stop_propagation();
                                if let Some(action) = pick.clicked(&source, e.modifiers()) {
                                    dispatch(p, source.clone(), action, w, cx);
                                }
                            },
                        ));
                        if f.list && !f.read_only {
                            let value = target.bind(value, Some(i), cx, drop_field.clone());
                            let source = src.clone();
                            let remove = edit(Op::RemoveItem(i));
                            let control =
                                div()
                                    .id(("remove-window-item", item_id))
                                    .on_click(cx.listener(move |p, _, w, cx| {
                                        cx.stop_propagation();
                                        dispatch(p, source.clone(), remove.clone(), w, cx)
                                    }));
                            values = values.child(crate::properties::list_chip(
                                value, &f.key, i, hover, control, lang,
                            ));
                        } else {
                            values = values.child(value);
                        }
                    }
                    if f.list || f.values.is_empty() {
                        values = values.child(
                            button(lang.text("+ Значение", "+ Value").into(), edit(Op::Append))
                                .when(cursor == Some((index, f.values.len() + 2)), |el| {
                                    el.bg(hover)
                                }),
                        );
                    }
                    list = list.child(row.child(values));
                }
                {
                    list = list.child(
                        button(
                            lang.text("+ Добавить свойство", "+ Add property").into(),
                            Pick::Edit(String::new(), Op::Add(Format::Text)),
                        )
                        .when(cursor == Some((fields.len(), 1)), |el| el.bg(hover))
                        .text_color(d.accent()),
                    );
                }
            }
        }
        let source_row = src.fields.as_ref().map_or(1, |fields| fields.len() + 1);
        list.child(
            button(lang.text("Открыть YAML", "Open YAML").into(), Pick::Source)
                .when(cursor == Some((source_row, 1)), |el| el.bg(hover))
                .text_xs(),
        )
    }

    pub(super) fn inline_fields(&self, t: &Tab, d: &Desk, cx: &Context<Self>) -> impl IntoElement {
        Desk::property_layer(
            t,
            Self::render_fields(Self::pick_field, self.field_snapshot(t, cx), d, None, cx),
        )
    }

    pub(super) fn detached_field_form(
        &self,
        parent: &Entity<Desk>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if let Some(sheet) = &self.field_sheet
            && !sheet.focus.contains_focused(w, cx)
            && !sheet.edit.as_ref().is_some_and(|f| f.composing(cx))
        {
            sheet.focus.focus(w, cx);
        }
        let d = parent.read(cx);
        div()
            .relative()
            .size_full()
            .bg(d.panel())
            .text_color(rgb(if d.appearance.light {
                0x272433
            } else {
                0xeeeaf9
            }))
            .capture_key_down(cx.listener(|p, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    p.field_key(e, w, cx);
                }
            }))
            .children(self.field_overlay(d, false, cx))
    }

    pub(super) fn field_overlay(
        &self,
        d: &Desk,
        attached: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let lang = d.appearance.language;
        let sheet = self.field_sheet.as_ref()?;
        let hover = d.selected();
        let mut body = div().flex().flex_col().gap_2();
        if let Some(f) = &sheet.edit {
            let title = match f.action {
                Op::Add(_) => lang.text("Новое свойство", "New property").to_string(),
                Op::Rename => format!("{} «{}»", lang.text("Переименовать", "Rename"), f.key),
                Op::RemoveItem(i) => format!(
                    "{} {} {} «{}»?",
                    lang.text("Удалить элемент", "Delete item"),
                    i + 1,
                    lang.text("из списка", "from list"),
                    f.key
                ),
                Op::MoveProperty(_) | Op::MoveItem { .. } => {
                    reorder::title(f.action, &f.key, lang)?
                }
                Op::Delete => format!(
                    "{} «{}» {}",
                    lang.text("Удалить", "Delete"),
                    f.key,
                    lang.text("со всеми значениями?", "and all its values?")
                ),
                Op::Convert(_) => {
                    format!("{} · {}", lang.text("Изменить тип", "Change type"), f.key)
                }
                Op::Value(_) => f.key.clone(),
                Op::Append => format!(
                    "{} · {}",
                    lang.text("Добавить значение", "Add value"),
                    f.key
                ),
            };
            body = body.child(div().font_weight(FontWeight::SEMIBOLD).child(title));
            if matches!(f.action, Op::Add(_) | Op::Rename) {
                body = body.child(Input::new(&f.name));
            }
            if matches!(f.action, Op::Add(_)) {
                body = body.children(d.property_suggestions(
                    &f.existing,
                    &f.completion,
                    &f.name,
                    cx,
                    Self::set_field_name,
                ));
            }
            if matches!(f.action, Op::Add(_) | Op::Convert(_)) {
                let mut types = div().flex().flex_wrap().gap_1();
                for (i, (kind, _)) in TYPES.into_iter().enumerate() {
                    if !f.draft.items.is_empty() && kind != Format::List {
                        continue;
                    }
                    let label = crate::properties::type_label(kind, lang);
                    let op = if matches!(f.action, Op::Add(_)) {
                        Op::Add(kind)
                    } else {
                        Op::Convert(kind)
                    };
                    types = types.child(
                        div()
                            .id(("window-field-type", i))
                            .px_2()
                            .py_1()
                            .cursor_pointer()
                            .rounded_md()
                            .when(f.action == op, |b| b.bg(hover))
                            .hover(move |b| b.bg(hover))
                            .child(label)
                            .on_click(cx.listener(move |p, _, _, cx| {
                                if let Some(sheet) = &mut p.field_sheet
                                    && let Some(form) = &mut sheet.edit
                                {
                                    form.manual_type = true;
                                    form.action = op;
                                    sheet.error = None;
                                    cx.notify();
                                }
                            })),
                    );
                }
                body = body.child(types);
            }
            if matches!(f.action, Op::Add(_) | Op::Value(_) | Op::Append) {
                body = body.child(Input::new(&f.value));
                if attached {
                    body = body.children(f.draft.controls(
                        d,
                        f.action,
                        &f.value,
                        cx,
                        Self::stage_field,
                    ));
                }
                if attached
                    && matches!(
                        f.action,
                        Op::Add(Format::Text | Format::List) | Op::Value(_) | Op::Append
                    )
                {
                    body = body.children(f.completion.buttons(
                        d,
                        &f.value,
                        cx,
                        Self::choose_field_link,
                    ));
                }
                let kind = f.input_kind(&sheet.source);
                if matches!(kind, Some(Format::Date | Format::DateTime)) {
                    let datetime = kind == Some(Format::DateTime);
                    let month = f
                        .month
                        .clone()
                        .or_else(|| vault::Journal::default().clock_text(false).ok());
                    body = d.date_controls(
                        body,
                        datetime,
                        month.as_deref(),
                        &f.value.read(cx).value(),
                        None,
                        cx,
                        Self::pick_field_date,
                    );
                }
                if kind == Some(Format::Boolean) {
                    body = body.child(d.boolean_controls(
                        &f.value.read(cx).value(),
                        cx,
                        Self::choose_field_value,
                    ));
                }
            }
            let current = attached
                && d.workspace.properties
                && self.blank.active.is_none()
                && self.id == Some(sheet.source.id)
                && self.readers.contains_key(&sheet.source.id) == sheet.source.reading
                && d.tabs
                    .iter()
                    .any(|t| sheet.source.current(t, cx) && t.conflict.is_none());
            if !current {
                body = body.child(div().text_sm().child(lang.text(
                    "Источник изменился или недоступен. Скопируйте ввод перед отменой.",
                    "Source changed or unavailable. Copy your input before cancelling.",
                )));
            }
            let mut can_apply = current;
            if preview_only(f.action) {
                match f.preview(&sheet.source, cx) {
                    Ok((before, after)) => {
                        body = body.child(
                            div()
                                .map(crate::fonts::code_style)
                                .text_sm()
                                .child(format!("− {before}")),
                        );
                        if !after.is_empty() {
                            body = body.child(
                                div()
                                    .map(crate::fonts::code_style)
                                    .text_color(d.accent())
                                    .child(format!("+ {after}")),
                            );
                        }
                    }
                    Err(message) => {
                        can_apply = false;
                        body = body.child(message);
                    }
                }
            }
            let mut actions = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .children(f.draft.copy_button(lang))
                .children(f.draft.pending_button(lang));
            if matches!(f.action, Op::Rename | Op::Add(_)) {
                actions = actions.child(copy_field_input(
                    &f.name,
                    lang.text("Копировать имя", "Copy name"),
                ));
            }
            if matches!(f.action, Op::Add(_) | Op::Value(_) | Op::Append) {
                actions = actions.child(copy_field_input(
                    &f.value,
                    lang.text("Копировать значение", "Copy value"),
                ));
            }
            if current
                && (matches!(f.action, Op::Value(_))
                    || sheet
                        .source
                        .fields
                        .as_ref()
                        .is_ok_and(|fields| yaml::can_delete_field(fields, &f.key)))
                && let Some(removal) = removal_action(f.action, f.kind == Some(Format::List))
            {
                let key = f.key.clone();
                let source = sheet.source.clone();
                actions = actions.child(
                    div()
                        .id("field-delete")
                        .role(Role::Button)
                        .aria_label(removal_label(removal, lang))
                        .cursor_pointer()
                        .px_2()
                        .py_1()
                        .child(removal_label(removal, lang))
                        .on_click(cx.listener(move |p, _, w, cx| {
                            p.pick_field(source.clone(), Pick::Edit(key.clone(), removal), w, cx)
                        })),
                );
            }
            if can_apply {
                actions = actions.child(
                    div()
                        .id("field-apply")
                        .role(Role::Button)
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(d.accent())
                        .text_color(rgb(0xffffff))
                        .child(if matches!(f.action, Op::Delete | Op::RemoveItem(_)) {
                            lang.text("Подтвердить удаление", "Confirm deletion")
                        } else {
                            lang.text("Применить", "Apply")
                        })
                        .on_click(cx.listener(|p, _, w, cx| p.save_field(w, cx))),
                );
            }
            body = body.child(actions);
        } else {
            body = Self::render_fields(Self::pick_field, sheet.source.clone(), d, sheet.cursor, cx);
        }
        if let Some(error) = &sheet.error {
            body = body.child(div().text_sm().child(error.clone()));
        }
        let panel = div()
            .track_focus(&sheet.focus)
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .shadow_lg()
            .bg(d.panel())
            .min_h_0()
            .max_w(px(560.))
            .w_full()
            .p_3()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_xs()
                            .text_color(d.accent())
                            .child(format!(
                                "{} · {}",
                                lang.text("СВОЙСТВА", "PROPERTIES"),
                                sheet.source.path
                            )),
                    )
                    .child(
                        div()
                            .id("field-close")
                            .role(Role::Button)
                            .aria_label(if sheet.edit.is_some() {
                                lang.text("Отменить", "Cancel")
                            } else {
                                lang.text("Закрыть", "Close")
                            })
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .child(if sheet.edit.is_some() {
                                lang.text("Отменить", "Cancel")
                            } else {
                                lang.text("Закрыть", "Close")
                            })
                            .on_click(cx.listener(|p, _, _, cx| p.dismiss_fields(cx))),
                    ),
            )
            .child(
                body.id("window-field-body")
                    .min_h_0()
                    .track_scroll(&sheet.scroll)
                    .overflow_y_scroll(),
            )
            .when(sheet.edit.is_none(), |panel| {
                panel.child(sheet.navigation_hint(d))
            });
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000066))
                .flex()
                .flex_col()
                .items_center()
                .p_3()
                .pt_8()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|p, _, w, cx| {
                        cx.stop_propagation();
                        if p.guard_field_close(cx) {
                            p.dismiss_fields(cx)
                        } else {
                            w.prevent_default();
                        }
                    }),
                )
                .child(panel),
        )
    }
}
