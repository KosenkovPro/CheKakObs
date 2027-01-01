type ActivationResult = (Value, Option<(Activation, Modifiers)>);

use super::*;
use crate::properties::reorder;
use vault::properties::{Action as Op, Format, PropertyLink};

#[derive(Clone, PartialEq, Eq)]
enum Target {
    Edit(String, Op),
    Check(String, bool),
    Search(String, bool),
    Tag(String),
    Link(PropertyLink),
    Web(String),
}

impl Target {
    fn resolve(d: &Desk, from: &str, f: &Field, item: usize) -> Option<Self> {
        let v = f.values.get(item)?;
        if let Some(tag) = vault::tags::property_tag(&f.key, &v.text) {
            return d
                .workspace
                .search_enabled
                .then(|| Self::Tag(tag.to_owned()));
        }
        if d.workspace.web
            && let Some(url) = v.web_link()
        {
            return Some(Self::Web(url));
        }
        d.rendered_property_link(from, v).map(Self::Link)
    }

    fn destination(&self) -> &str {
        match self {
            Self::Edit(key, _) | Self::Check(key, _) => key,
            Self::Tag(tag) | Self::Search(tag, _) => tag,
            Self::Web(url) => url,
            Self::Link(link) => &link.path,
        }
    }
    fn operation(&self) -> &'static str {
        match self {
            Self::Edit(_, Op::Add(_)) => "add",
            Self::Edit(_, Op::Rename) => "rename",
            Self::Edit(_, Op::Convert(_)) => "convert",
            Self::Edit(_, Op::Delete) => "removeProperty",
            Self::Edit(_, Op::RemoveItem(_)) => "removeItem",
            Self::Edit(_, Op::Append) => "append",
            Self::Edit(_, _) => "editValue",
            Self::Check(..) => "check",
            Self::Search(_, true) => "searchValue",
            Self::Search(_, false) => "searchProperty",
            Self::Tag(_) => "searchTag",
            Self::Link(l) if l.kind == vault::FileKind::MissingNote => "prepareNote",
            Self::Web(_) => "web",
            Self::Link(_) => "follow",
        }
    }
}

#[derive(Clone)]
pub(crate) struct Activation {
    fields: std::sync::Weak<()>,
    below: bool,
    page: usize,
    field: usize,
    item: usize,
    target: Target,
    from: String,
}

impl Activation {
    pub(crate) fn command(
        self,
        d: &Desk,
        tab: &Tab,
        panel: Option<Panel<'_>>,
        m: Modifiers,
    ) -> Option<Cmd> {
        let from = &tab.n.path;
        let panel = panel?;
        if &self.from != from
            || panel.position() != (false, self.page)
            || !self.fields.ptr_eq(&Arc::downgrade(&panel.fields.id))
            || d.mcp_dialog_open()
        {
            return None;
        }
        if let Target::Edit(key, op) = self.target {
            if !matches!(op, Op::Add(_))
                && vault::properties::values_only(&panel.fields.values)
                && !panel.fields.values.get(self.field)?.allows_nested_edit(op)
            {
                return None;
            }
            if let Op::Convert(kind) = op {
                let field = panel.fields.values.get(self.field)?;
                if field.key != key || field.conversion_target(&d.workspace) != Some(kind) {
                    return None;
                }
            }
            if op.is_move() {
                let (item, to) = match op {
                    Op::MoveProperty(to) => (None, to),
                    Op::MoveItem { from, to } => (Some(from), to),
                    _ => return None,
                };
                if panel.fields.values.get(self.field)?.key != key
                    || reorder::movement(&panel.fields.values, self.field, item, to) != Some(op)
                {
                    return None;
                }
            }
            return Some(match op {
                Op::Add(_) => Cmd::AddInlineProperty,
                _ => Cmd::Property(key, op, from.clone(), tab.n.rev.clone()),
            });
        }
        let f = panel.fields.values.get(self.field)?;
        match self.target {
            Target::Check(key, checked)
                if f.key == key && !f.read_only && d.workspace.properties =>
            {
                let v = f.values.get(self.item)?;
                if v.kind != Kind::Boolean || v.text != checked.to_string() {
                    return None;
                }
                if crate::hotkeys::primary(m) {
                    return d
                        .workspace
                        .search_enabled
                        .then(|| f.search_query(Some(self.item)))
                        .flatten()
                        .map(Cmd::SearchProperty);
                }
                Some(Cmd::CheckProperty(
                    key,
                    self.item,
                    checked,
                    from.clone(),
                    tab.n.rev.clone(),
                ))
            }
            Target::Search(query, value)
                if d.workspace.search_enabled
                    && f.search_query(value.then_some(self.item)).as_ref() == Some(&query) =>
            {
                Some(Cmd::SearchProperty(query))
            }
            Target::Tag(tag)
                if d.workspace.search_enabled
                    && vault::tags::property_tag(&f.key, &f.values.get(self.item)?.text)
                        == Some(tag.as_str()) =>
            {
                Some(Cmd::SearchTag(tag, m.shift))
            }
            Target::Web(url)
                if d.workspace.web
                    && f.values.get(self.item)?.web_link().as_ref() == Some(&url) =>
            {
                Some(Cmd::Link(self.from, url))
            }
            Target::Link(l) if d.v.journal_link_current(&d.workspace.journal, from, &l) => {
                if self.below {
                    return d
                        .can_split_document(&l.path)
                        .then(|| Cmd::property_below(self.from, l));
                }
                Some(Cmd::property_link(self.from, l, m))
            }
            _ => None,
        }
    }
}

pub(crate) type Handler = Rc<dyn Fn(Activation, Modifiers, &mut Window, &mut App)>;

impl Panel<'_> {
    pub(super) fn activation(
        &self,
        d: &Desk,
        from: &str,
        field: usize,
        item: usize,
    ) -> Option<Activation> {
        let target = Target::resolve(d, from, self.fields.values.get(field)?, item)?;
        Some(Activation {
            fields: Arc::downgrade(&self.fields.id),
            below: false,
            page: self.position().1,
            field,
            item,
            target,
            from: from.to_owned(),
        })
    }

    pub(super) fn check_action(
        &self,
        from: &str,
        field: usize,
        item: usize,
        checked: bool,
    ) -> Activation {
        let mut click = self.edit_action(from, field, Op::Value(item));
        click.target = Target::Check(self.fields.values[field].key.clone(), checked);
        click
    }

    fn search_action(
        &self,
        d: &Desk,
        from: &str,
        field: usize,
        item: Option<usize>,
    ) -> Option<Activation> {
        if !d.workspace.search_enabled {
            return None;
        }
        let query = self.fields.values.get(field)?.search_query(item)?;
        Some(Activation {
            fields: Arc::downgrade(&self.fields.id),
            below: false,
            page: self.position().1,
            field,
            item: item.unwrap_or(0),
            target: Target::Search(query, item.is_some()),
            from: from.to_owned(),
        })
    }

    pub(super) fn search_menu(
        &self,
        element: Stateful<Div>,
        d: &Desk,
        from: &str,
        index: usize,
        item: Option<usize>,
        run: Handler,
    ) -> AnyElement {
        let Some(click) = self.search_action(d, from, index, item) else {
            return element.into_any_element();
        };
        let label = click.search_label(d);
        element
            .context_menu(move |menu, _, _| {
                let click = click.clone();
                let run = run.clone();
                menu.item(
                    PopupMenuItem::new(label)
                        .on_click(move |_, w, cx| run(click.clone(), Modifiers::default(), w, cx)),
                )
            })
            .into_any_element()
    }

    pub(super) fn reorder(
        &self,
        element: Stateful<Div>,
        d: &Desk,
        from: &str,
        index: usize,
        item: Option<usize>,
        run: Handler,
    ) -> AnyElement {
        let lang = d.appearance.language;
        let f = &self.fields.values[index];
        let mut options = Vec::new();
        if let Some(i) = item {
            options.push((
                lang.text("Изменить значение…", "Edit value…"),
                self.edit_action(from, index, Op::Value(i)),
            ));
        } else {
            options.push((
                lang.text("Переименовать свойство…", "Rename property…"),
                self.edit_action(from, index, Op::Rename),
            ));
            if let Some(kind) = f.conversion_target(&d.workspace) {
                options.push((
                    lang.text("Изменить тип…", "Change type…"),
                    self.edit_action(from, index, Op::Convert(kind)),
                ));
            }
        }
        if let Some(click) = self.search_action(d, from, index, item) {
            options.push((click.search_label(d), click));
        }
        let current = item.unwrap_or(index);
        let count = if item.is_some() {
            f.values.len()
        } else {
            self.fields.values.len()
        };
        let mut previous = None;
        for (to, label) in [
            (0, lang.text("Переместить в начало…", "Move to start…")),
            (
                current.saturating_sub(1),
                lang.text(
                    "Переместить на позицию назад…",
                    "Move one position earlier…",
                ),
            ),
            (
                current + 1,
                lang.text("Переместить на позицию вперёд…", "Move one position later…"),
            ),
            (
                count.saturating_sub(1),
                lang.text("Переместить в конец…", "Move to end…"),
            ),
        ] {
            if previous != Some(to)
                && let Some(op) = reorder::movement(&self.fields.values, index, item, to)
            {
                options.push((label, self.edit_action(from, index, op)));
                previous = Some(to);
            }
        }
        let source = item.map(Op::Value).unwrap_or(Op::Rename);
        if let Some(removal) = crate::properties::removal_action(source, f.list) {
            options.push((
                crate::properties::removal_label(removal, lang),
                self.edit_action(from, index, removal),
            ));
        }
        let menu_run = run.clone();
        let fields = Arc::downgrade(&self.fields.id);
        let page = self.position().1;
        let from = from.to_owned();
        let target = reorder::ReadingTarget {
            fields: &self.fields.id,
            page,
            index,
            field: &self.fields.values[index],
            accent: d.accent(),
        };
        target
            .bind(element, item, move |field, key, op, w, cx| {
                let click = Activation {
                    fields: fields.clone(),
                    below: false,
                    page,
                    field,
                    item: if let Op::MoveItem { from, .. } = op {
                        from
                    } else {
                        0
                    },
                    target: Target::Edit(key, op),
                    from: from.clone(),
                };
                // Open the existing review after GPUI releases the drag.
                let run = run.clone();
                w.defer(cx, move |w, cx| run(click, Modifiers::default(), w, cx));
            })
            .context_menu(move |mut menu, _, _| {
                for (label, click) in &options {
                    let click = click.clone();
                    let run = menu_run.clone();
                    menu = menu.item(PopupMenuItem::new(*label).on_click(move |_, w, cx| {
                        run(click.clone(), Modifiers::default(), w, cx);
                    }));
                }
                menu
            })
            .into_any_element()
    }

    pub(super) fn edit_action(&self, from: &str, field: usize, op: Op) -> Activation {
        let key = if matches!(op, Op::Add(_)) {
            from.to_owned()
        } else {
            self.fields.values[field].key.clone()
        };
        Activation {
            fields: Arc::downgrade(&self.fields.id),
            below: false,
            page: self.position().1,
            field,
            item: if let Op::Value(item) | Op::RemoveItem(item) = op {
                item
            } else {
                0
            },
            target: Target::Edit(key, op),
            from: from.to_owned(),
        }
    }

    pub(crate) fn actions(
        &self,
        d: &Desk,
        from: &str,
        id: EntityId,
        writable: bool,
        name: &str,
        a: &Value,
    ) -> Result<ActivationResult, &'static str> {
        let (folded, page) = self.position();
        let mut actions = Vec::new();
        let mut web_links = Vec::new();
        let mut selected = None;
        let mut moving = false;
        let fields = &self.fields.values;
        let only = vault::properties::values_only(fields);
        if !folded && self.fields.source_lines.is_none() {
            if writable {
                let mut offer = |field: usize, op| {
                    if only && !matches!(op, Op::Add(_)) && !fields[field].allows_nested_edit(op) {
                        return;
                    }
                    let click = self.edit_action(from, field, op);
                    let operation = click.target.operation();
                    let destination = click.target.destination();
                    if destination.len() > 4096 || destination.is_empty() {
                        return;
                    }
                    let mut row = json!({"field":field,"item":click.item,"operation":operation,"destination":destination});
                    if let Op::Value(item) = op {
                        let value = &fields[field].values[item];
                        if value.kind == Kind::Boolean {
                            row["checked"] = json!(value.text == "true");
                        }
                        row["label"] = json!(
                            display_value(&self.fields.values[field].values[item])
                                .chars()
                                .take(256)
                                .collect::<String>()
                        );
                    }
                    let movement = match op {
                        Op::Rename if reorder::has_neighbor(fields, field) => {
                            Some(("moveProperty", fields.len()))
                        }
                        Op::Value(_) if fields[field].list && fields[field].values.len() > 1 => {
                            Some(("moveItem", fields[field].values.len()))
                        }
                        _ => None,
                    };
                    if let Some((kind, count)) = movement {
                        row["move"] = json!({"operation":kind,"count":count});
                    }
                    if a["field"] == field && a["item"] == click.item {
                        if a["operation"] == operation {
                            selected = Some(click);
                        } else if movement.is_some_and(|(kind, _)| a["operation"] == kind) {
                            moving = true;
                            selected = Some(click);
                        }
                    }
                    actions.push(row);
                };
                offer(0, Op::Add(Format::Text));
                for &(i, start, end) in &self.fields.pages[page] {
                    let field = &self.fields.values[i];
                    if field.read_only {
                        continue;
                    }
                    offer(i, Op::Rename);
                    offer(i, Op::Delete);
                    if let Some(kind) = field.conversion_target(&d.workspace) {
                        offer(i, Op::Convert(kind));
                    }
                    if (field.list || field.values.is_empty()) && end == field.values.len() {
                        offer(i, Op::Append);
                    }
                    for j in start..end {
                        offer(i, Op::Value(j));
                        if field.list {
                            offer(i, Op::RemoveItem(j));
                        }
                    }
                }
            }
            for &(i, start, end) in &self.fields.pages[page] {
                if d.workspace.search_enabled {
                    for item in std::iter::once(None).chain((start..end).map(Some)) {
                        let Some(click) = self.search_action(d, from, i, item) else {
                            continue;
                        };
                        let operation = click.target.operation();
                        actions.push(json!({"field":i,"item":click.item,"operation":operation,"destination":click.target.destination()}));
                        if a["operation"] == operation && a["field"] == i && a["item"] == click.item
                        {
                            selected = Some(click);
                        }
                    }
                }
                for item in start..end {
                    let Some(click) = self.activation(d, from, i, item) else {
                        continue;
                    };
                    if let Target::Web(url) = &click.target {
                        // Network navigation uses the reviewed desktop_web_open tool only.
                        web_links.push(json!({"field":i,"item":item,"url":url}));
                        continue;
                    }
                    let field = &self.fields.values[i];
                    let label = display_value(&field.values[item]);
                    let mut row = json!({"field":i,"item":item,"operation":click.target.operation(),
                        "key":field.key.chars().take(128).collect::<String>(),
                        "label":label.chars().take(256).collect::<String>(),
                        "destination":click.target.destination()});
                    if let Target::Link(link) = &click.target {
                        row["kind"] = json!(link.kind);
                        row["canOpenWindow"] = json!(d.can_window_document(link.kind, &link.path));
                        row["canSplit"] = json!(
                            crate::navigation::LinkOpen::supports_split(link.kind)
                                && d.can_split_document(&link.path)
                        );
                        row["daily"] = json!(link.daily);
                    }
                    if a["operation"] == click.target.operation()
                        && a["field"] == i
                        && a["item"] == item
                    {
                        selected = Some(click);
                    }
                    actions.push(row);
                }
            }
        }
        let mut types = Vec::new();
        if !folded && self.fields.source_lines.is_none() {
            for &(i, _, _) in &self.fields.pages[page] {
                let f = &fields[i];
                types.push(json!({"field":i,"name":f.key,"format":f.format(),"valuesOnly":only,
                    "suggestedFormat":d.workspace.property_type(&f.key),
                    "typeMismatch":f.type_mismatch(&d.workspace).is_some(),"readOnly":f.read_only || !writable}));
            }
        }
        let token = crate::mcp_session::digest_hex(&format!(
            "{id:?}/{:p}/{:p}/{from:?}/{page}/{folded}/{:?}/{actions:?}/{types:?}/{web_links:?}",
            Arc::as_ptr(&d.vault_session),
            Arc::as_ptr(&self.fields.id),
            d.workspace.journal
        ));
        if name == "desktop_reading_properties" {
            return Ok((
                json!({"path":from,"token":token,"header":self.describe(),"actions":actions,"webLinks":web_links,"types":types}),
                None,
            ));
        }
        if name != "desktop_reading_property_control" || a["token"] != token || a["path"] != from {
            return Err("Refresh desktop_reading_properties");
        }
        let mut click = selected.ok_or("Choose a visible property action")?;
        if moving {
            let to = a["to"]
                .as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .ok_or("Supply a zero-based to index")?;
            let item = (a["operation"] == "moveItem").then_some(click.item);
            let op = reorder::movement(fields, click.field, item, to)
                .ok_or("Invalid or unchanged destination")?;
            click = self.edit_action(from, click.field, op);
        } else if a.get("to").is_some() {
            return Err("Only reorder operations take to");
        }
        if a["destination"] != click.target.destination() {
            return Err("Property action changed");
        }
        if let Target::Link(link) = &click.target
            && link.kind == vault::FileKind::MissingNote
        {
            d.v.check_missing_property(&d.workspace.journal, from, link)?;
        }
        let mut m = Modifiers::default();
        match &click.target {
            Target::Edit(..) | Target::Search(..)
                if a.get("paneType").is_none() && a.get("toggle").is_none() => {}
            Target::Tag(_) if a.get("paneType").is_none() => m.shift = a["toggle"] == true,
            Target::Link(l) if a.get("toggle").is_none() => {
                if a["paneType"] == "window" && !d.can_window_document(l.kind, &l.path) {
                    return Err("Window destination unavailable");
                }
                click.below = a["paneType"] == "down";
                if (click.below || a["paneType"] == "split") && !d.can_split_document(&l.path) {
                    return Err("Split destination unavailable");
                }
                m = crate::navigation::LinkOpen::property_modifiers(
                    l.kind,
                    if click.below {
                        Some("split")
                    } else {
                        a["paneType"].as_str()
                    },
                )
                .ok_or("Unsupported property destination pane")?;
            }
            _ => return Err("Use toggle for tags and paneType for links"),
        }
        Ok((json!({"dispatched":true,"saved":false}), Some((click, m))))
    }
}

impl Activation {
    fn search_label(&self, d: &Desk) -> &'static str {
        let lang = d.appearance.language;
        if matches!(self.target, Target::Search(_, true)) {
            lang.text(
                "Найти заметки с этим значением",
                "Find notes with this value",
            )
        } else {
            lang.text(
                "Найти заметки с этим свойством",
                "Find notes with this property",
            )
        }
    }

    pub(super) fn decorate(self, element: Div, d: &Desk, run: Handler) -> Stateful<Div> {
        self.decorate_with_hint(element, d, run, None)
    }

    pub(super) fn decorate_with_hint(
        self,
        element: Div,
        d: &Desk,
        run: Handler,
        hint: Option<&str>,
    ) -> Stateful<Div> {
        let lang = d.appearance.language;
        let (label, missing) = match &self.target {
            Target::Edit(_, op) => (
                match op {
                    Op::Add(_) => lang.text("Добавить свойство", "Add property"),
                    Op::Convert(_) => lang.text("Изменить тип", "Change type"),
                    Op::Rename => lang.text("Переименовать свойство", "Rename property"),
                    Op::Append => lang.text("Добавить значение", "Add value"),
                    _ => lang.text("Изменить значение", "Edit value"),
                },
                false,
            ),
            Target::Check(_, true) => (lang.text("Снять флажок", "Uncheck"), false),
            Target::Check(_, false) => (lang.text("Установить флажок", "Check"), false),
            Target::Search(..) => (self.search_label(d), false),
            Target::Tag(_) => (lang.text("Найти тег", "Search tag"), false),
            Target::Link(l) if l.kind == vault::FileKind::MissingNote => {
                (lang.text("Подготовить заметку", "Prepare note"), true)
            }
            Target::Link(l) if l.daily.is_some() => (
                lang.text("Открыть ежедневную заметку", "Open daily note"),
                false,
            ),
            Target::Web(_) => (lang.text("Открыть веб-страницу", "Open web page"), false),
            Target::Link(_) => (lang.text("Открыть ссылку", "Follow link"), false),
        };
        let title = format!(
            "{label} · {}",
            hint.unwrap_or_else(|| self.target.destination())
        );
        element
            .id(SharedString::from(format!(
                "reading-property-{}-{}-{}",
                self.field,
                self.item,
                self.target.operation()
            )))
            .map(|el| {
                if let Target::Check(_, checked) = &self.target {
                    let accent = d.accent();
                    el.role(Role::CheckBox)
                        .aria_toggled(if *checked {
                            Toggled::True
                        } else {
                            Toggled::False
                        })
                        .border_1()
                        .border_color(transparent_black())
                        .focus_visible(move |s| s.border_color(accent))
                } else {
                    el.role(Role::Button)
                }
            })
            .tab_index(0)
            .focus_visible(|el| el.underline())
            .aria_label(title.clone())
            .cursor_pointer()
            .when(
                !matches!(self.target, Target::Edit(..) | Target::Check(..)),
                |el| {
                    if matches!(self.target, Target::Link(_) | Target::Web(_)) {
                        crate::reading::colors::property_link(
                            el,
                            d.appearance.light,
                            matches!(self.target, Target::Web(_)),
                            missing,
                            d.accent(),
                            f32::from(d.appearance.note_font()),
                        )
                    } else {
                        el.text_color(d.accent()).hover(|el| el.underline())
                    }
                },
            )
            .when(
                matches!(self.target, Target::Edit(..) | Target::Check(..)),
                |el| {
                    let hover = d.chrome_hover();
                    el.rounded_sm().hover(move |e| e.bg(hover))
                },
            )
            .when(
                missing && !crate::reading::colors::custom_missing_opacity(d.appearance.light),
                |el| el.opacity(0.65),
            )
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(title.clone()).build(w, cx))
            .on_click(move |event, w, cx| {
                cx.stop_propagation();
                run(self.clone(), event.modifiers(), w, cx);
            })
    }
}
