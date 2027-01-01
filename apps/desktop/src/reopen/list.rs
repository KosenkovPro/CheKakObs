//! Closed views are session-local metadata. Reopening always goes through
//! the normal document loader, never through an editor buffer snapshot.
use super::*;
use crate::mcp_session::{digest_hex, record_page};
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenu},
};
use serde_json::{Value, json};

pub(crate) struct Row {
    pub kind: &'static str,
    pub path: Option<String>,
    pub detail: String,
    pub pinned: Option<bool>,
    pub reading: Option<bool>,
    pub visual: Option<usize>,
    position: Option<Value>,
    preview: Option<vault::PreviewTarget>,
}
impl Row {
    pub fn note(v: &View, visual: usize, lang: vault::UiLanguage) -> Self {
        Self {
            kind: "note",
            preview: Some(
                crate::navigation::trail::Point {
                    path: &v.path,
                    linked: None,
                    view: Some(v),
                    editor: None,
                }
                .preview(),
            ),
            path: Some(v.path.clone()),
            detail: if v.reading == Some(true) {
                lang.text("Чтение", "Reading")
            } else {
                lang.text("Правка", "Editing")
            }
            .into(),
            position: Some(json!({
                "readingAnchorByte":v.reading_anchor.map(|(at, _)| at),
                "editorAnchorByte":v.scroll_anchor.map(|(at, _)| at),
                "editorAnchorFraction":v.scroll_anchor.map(|(_, part)| part),
                "blockScroll":v.block_scroll,"liveOverride":v.live_override,
                "selectionCount":v.selections.len(),
                "primary":v.selections.first().map(|(start,end,rev)| json!({
                    "startByte":start,"endByte":end,"reversed":rev
                }))
            })),
            pinned: Some(v.pinned),
            reading: v.reading,
            visual: Some(visual),
        }
    }
    pub fn blank(
        d: &Desk,
        link: Option<&popout::linked::Linked>,
        quick: Option<&tabs::QuickTab>,
        visual: usize,
    ) -> Self {
        let mut row = Self {
            kind: "blank",
            preview: None,
            position: None,
            path: None,
            detail: d
                .appearance
                .language
                .text("Новая вкладка", "New tab")
                .into(),
            pinned: None,
            reading: None,
            visual: Some(visual),
        };
        if let Some(l) = link {
            row.kind = "linked";
            row.path = Some(l.path(d).to_owned());
            row.preview = Some(vault::PreviewTarget::File(l.path(d).to_owned(), None));
            row.detail = d
                .appearance
                .language
                .text("Связанный вид", "Linked view")
                .into();
            row.pinned = Some(l.pinned.get());
        } else if let Some(q) = quick {
            let saved = q.borrow();
            if saved.valid() && *saved != vault::QuickTab::default() {
                let lang = d.appearance.language;
                row.kind = "search";
                row.detail = lang.text("Быстрый переход", "Quick switcher").to_owned();
                if !saved.query.is_empty() {
                    row.detail.push_str(&format!(" · «{}»", saved.query));
                }
                row.detail
                    .push_str(&format!(" · №{}", saved.offset + saved.selected + 1));
                if let Some(path) = &saved.path {
                    row.detail.push_str(&format!(" · {path}"));
                }
                row.position = Some(json!({"quick":{
                    "query":saved.query,"offset":saved.offset,"selected":saved.selected,"path":saved.path
                }}));
            }
        }
        row
    }
    fn with_place(mut self, desk: &Desk, place: &Place) -> Self {
        let position = self.position.get_or_insert_with(|| json!({}));
        let group = place.visual_group(desk);
        position["visualGroup"] = json!(group);
        position["reopenGroup"] = json!(if group.is_some() {
            "original"
        } else if place.can_restore_split(desk) {
            "restoreSplit"
        } else {
            "current"
        });
        if !matches!(
            self.kind,
            "graph" | "web" | "video" | "audio" | "image" | "media"
        ) {
            position["documentSlot"] = json!(place.document_slot);
        }
        self
    }

    fn value(&self, index: usize) -> Value {
        json!({"index":index,"kind":self.kind,"path":self.path,"label":self.detail,"pinned":self.pinned,"reading":self.reading,"slot":self.visual,"position":self.position,"canPreview":self.preview.is_some()})
    }
}
pub(crate) struct List {
    rows: Vec<Row>,
    token: String,
}
pub(crate) enum Action {
    Read(Value),
    Restore(usize),
    Preview(vault::PreviewTarget),
    Forget(Option<usize>),
}

// The visible list is newest first, while both stacks append at the end.
pub(crate) fn forget<T>(stack: &mut Vec<T>, epoch: &mut u64, index: Option<usize>) -> usize {
    let count = stack.len();
    if let Some(i) = index {
        if i >= count {
            return 0;
        }
        stack.remove(count - 1 - i);
    } else {
        stack.clear();
    }
    let removed = count - stack.len();
    if removed > 0 {
        *epoch = epoch.wrapping_add(1);
    }
    removed
}
impl List {
    pub fn new(id: EntityId, epoch: u64, mut rows: Vec<Row>, d: &Desk) -> Self {
        for row in &mut rows {
            if !d.workspace.page_preview
                || (row.kind == "base" && !d.workspace.bases)
                || (row.kind == "canvas" && !d.workspace.canvas)
            {
                row.preview = None;
            }
        }
        let token = digest_hex(
            &json!([
                format!("{id:?}"),
                epoch,
                rows.iter()
                    .enumerate()
                    .map(|(i, r)| (r.value(i), format!("{:?}", r.preview)))
                    .collect::<Vec<_>>()
            ])
            .to_string(),
        );
        Self { rows, token }
    }
    pub fn action(&self, name: &str, a: &Value) -> Result<Action, &'static str> {
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (matches!(name, "desktop_reopen" | "desktop_forget_closed")
            || offset > 0
            || a.get("itemOffset").is_some()
            || a.get("token").is_some())
            && a["token"] != self.token
        {
            return Err("Closed tabs changed. Refresh desktop_closed_tabs.");
        }
        if name == "desktop_forget_closed" {
            return match (a.get("index"), a.get("all")) {
                (Some(i), None) => i
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|&i| i < self.rows.len())
                    .map(|i| Action::Forget(Some(i)))
                    .ok_or("Invalid closed tab index"),
                (None, Some(Value::Bool(true))) => Ok(Action::Forget(None)),
                _ => Err("Supply one index or all=true"),
            };
        }
        if name == "desktop_reopen" {
            let i = a["index"].as_u64().ok_or("Specify index")? as usize;
            let row = self.rows.get(i).ok_or("Invalid closed tab index")?;
            match a.get("preview") {
                Some(Value::Bool(true)) => {
                    if a.get("url").is_some() {
                        return Err("Preview does not accept a URL");
                    }
                    return row
                        .preview
                        .clone()
                        .map(Action::Preview)
                        .ok_or("Preview unavailable for this closed tab");
                }
                None | Some(Value::Bool(false)) => {}
                _ => return Err("Expected boolean preview"),
            }
            if row.kind == "web" {
                if a["url"] != row.detail {
                    return Err("Confirm exact URL before reopening a web tab");
                }
            } else if a.get("url").is_some() {
                return Err("Only web tabs accept url");
            }
            return Ok(Action::Restore(i));
        }
        let total = self.rows.len();
        if offset > total {
            return Err("Invalid offset");
        }
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let (items, next) = record_page(
            a,
            offset,
            total,
            self.rows
                .iter()
                .enumerate()
                .skip(offset)
                .take(limit)
                .map(|(i, r)| r.value(i)),
        )?;
        Ok(Action::Read(
            json!({"items":items,"total":total,"token":self.token,"nextOffset":next}),
        ))
    }
    pub fn menu(
        self,
        mut menu: PopupMenu,
        lang: vault::UiLanguage,
        light: bool,
        w: &mut Window,
        cx: &mut Context<PopupMenu>,
        select: impl Fn(Action, &str, &mut Window, &mut App) + Clone + 'static,
    ) -> PopupMenu {
        if self.rows.is_empty() {
            return menu.label(lang.text("Нет закрытых вкладок", "No closed tabs"));
        }
        menu = menu
            .min_w(px(230.))
            .max_w(px(480.))
            .max_h(px(420.))
            .scrollable(true)
            .label(lang.text("Недавно закрытые вкладки", "Recently closed tabs"));
        let mut labels = Vec::with_capacity(self.rows.len());
        let mut previews = Vec::new();
        for (i, row) in self.rows.into_iter().enumerate() {
            let select = select.clone();
            let token = self.token.clone();
            let title = row
                .path
                .as_deref()
                .map(|p| {
                    let file = p.rsplit('/').next().unwrap_or(p);
                    file.strip_suffix(".md").unwrap_or(file)
                })
                .unwrap_or(&row.detail);
            let title = title.to_owned();
            let pinned = row.pinned == Some(true);
            let icon = match row.kind {
                "graph" => Icon::Graph,
                "linked" => Icon::SwitchEditor,
                "canvas" => Icon::Canvas,
                "base" => Icon::Table,
                "web" => Icon::Globe,
                "blank" => Icon::New,
                "search" => Icon::Search,
                "note" if row.reading == Some(true) => Icon::Read,
                _ => Icon::File,
            };
            let details = if let Some(path) = row.path {
                if let Some((folder, _)) = path.rsplit_once('/') {
                    format!("{} · {folder}", row.detail)
                } else {
                    row.detail
                }
            } else if row.kind == "web"
                && row
                    .position
                    .as_ref()
                    .is_some_and(|p| p["suspended"] == true)
            {
                lang.text("Без автозагрузки", "Suspended").into()
            } else {
                String::new()
            };
            let mut label = format!("{title} {details}");
            if pinned {
                label.push_str(lang.text(" · Закреплено", " · Pinned"));
            }
            if let Some(slot) = row.visual {
                if let Some(position) = &row.position {
                    match position["reopenGroup"].as_str() {
                        Some("original") => label.push_str(&format!(
                            " · {} {}",
                            lang.text("Группа", "Group"),
                            position["visualGroup"]
                        )),
                        Some("restoreSplit") => label
                            .push_str(lang.text(" · восстановить разделение", " · restore split")),
                        Some("current") => {
                            label.push_str(lang.text(" · в текущей группе", " · in current group"))
                        }
                        _ => {}
                    }
                }
                let kind = if matches!(row.kind, "web" | "video" | "audio" | "image" | "media") {
                    lang.text("Страница", "Page")
                } else if row.kind == "graph" {
                    lang.text("Граф", "Graph")
                } else {
                    lang.text("Вкладка", "Tab")
                };
                label.push_str(&format!(" · {kind} {}", slot + 1));
            }
            labels.push(label.clone());
            let preview = row.preview;
            let hint = if let Some(target) = &preview {
                previews.push((label.clone(), target.clone()));
                format!(
                    "{label}\n{}",
                    lang.text("Alt+щелчок · Предпросмотр", "Alt-click · Preview")
                )
            } else {
                label.clone()
            };
            menu = menu.item(
                PopupMenuItem::element(move |_, _| {
                    let hint = hint.clone();
                    div()
                        .id(("reopen-row", i))
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                        })
                        .flex()
                        .items_center()
                        .w(px(340.))
                        .gap_2()
                        .child(Desk::themed_glyph(icon, 15., light))
                        .child(div().min_w_0().flex_1().truncate().child(title.clone()))
                        .when(pinned, |d| {
                            d.child(Desk::themed_glyph(Icon::PinView, 13., light))
                        })
                        .child(
                            div()
                                .max_w(px(155.))
                                .truncate()
                                .text_xs()
                                .opacity(0.75)
                                .child(details.clone()),
                        )
                })
                .accessibility_label(label)
                .on_click(move |e, w, cx| {
                    if e.modifiers().alt {
                        if let Some(target) = &preview {
                            select(Action::Preview(target.clone()), &token, w, cx);
                        }
                    } else {
                        select(Action::Restore(i), &token, w, cx);
                    }
                }),
            );
        }
        if !previews.is_empty() {
            let choose = select.clone();
            let token = self.token.clone();
            menu = menu.submenu(
                lang.text("Предпросмотр", "Preview"),
                w,
                cx,
                move |mut sub, _, _| {
                    sub = sub.max_h(px(420.)).max_w(px(480.)).scrollable(true);
                    for (label, target) in &previews {
                        let choose = choose.clone();
                        let token = token.clone();
                        let target = target.clone();
                        sub = sub.item(PopupMenuItem::new(label.clone()).on_click(
                            move |_, w, cx| {
                                choose(Action::Preview(target.clone()), &token, w, cx);
                            },
                        ));
                    }
                    sub
                },
            );
        }
        let token = self.token;
        menu.separator().submenu(
            lang.text("Убрать из списка", "Remove from list"),
            w,
            cx,
            move |mut sub, _, _| {
                sub = sub.max_h(px(420.)).max_w(px(480.)).scrollable(true);
                for (i, label) in labels.iter().enumerate() {
                    let select = select.clone();
                    let token = token.clone();
                    sub =
                        sub.item(PopupMenuItem::new(label.clone()).on_click(move |_, w, cx| {
                            select(Action::Forget(Some(i)), &token, w, cx)
                        }));
                }
                let select = select.clone();
                let token = token.clone();
                sub.separator().item(
                    PopupMenuItem::new(
                        lang.text("Очистить список этого окна", "Clear this window’s list"),
                    )
                    .on_click(move |_, w, cx| select(Action::Forget(None), &token, w, cx)),
                )
            },
        )
    }
    pub fn matches(&self, token: &str) -> bool {
        self.token == token
    }
}

impl Desk {
    fn closed_list(&self, id: EntityId) -> List {
        let lang = self.appearance.language;
        let rows = self
            .closed
            .iter()
            .rev()
            .map(|entry| {
                let (kind, path, detail, visual) = match entry {
                    Closed::Blank(l, p, q) => {
                        return Row::blank(self, l.as_deref(), q.as_ref(), p.visual)
                            .with_place(self, p);
                    }
                    Closed::Note(v, p) => return Row::note(v, p.visual, lang).with_place(self, p),
                    Closed::File(v, p) => {
                        let (kind, title) = match v.as_ref() {
                            FileView::Board(_) => ("canvas", lang.text("Холст", "Canvas")),
                            FileView::Base(_) => ("base", lang.text("База", "Base")),
                            FileView::Pdf(_) => ("pdf", "PDF"),
                        };
                        (
                            kind,
                            Some(v.path().to_owned()),
                            title.to_owned(),
                            Some(p.visual),
                        )
                    }
                    Closed::Page {
                        state,
                        suspended,
                        place,
                        ..
                    } => (
                        state.kind(),
                        state.video_time.as_ref().map(|_| state.target.clone()),
                        if state.kind() == "image" {
                            lang.text("Изображение", "Image").to_owned()
                        } else if let Some(time) = &state.video_time {
                            let title = if *suspended {
                                lang.text("Без автозагрузки", "Suspended")
                            } else if state.kind() == "media" {
                                lang.text("Медиафайл", "Media")
                            } else if state.kind() == "audio" {
                                lang.text("Аудио", "Audio")
                            } else {
                                lang.text("Видео", "Video")
                            };
                            let range = vault::MediaTime::parse(&format!("video{time}"))
                                .map(|t| t.localized_range_label(lang))
                                .unwrap_or_else(|_| time.clone());
                            format!("{title} · {range}")
                        } else {
                            state.target.clone()
                        },
                        Some(place.visual),
                    ),
                    Closed::Graph(g, place) => (
                        "graph",
                        g.options.local.clone(),
                        if g.options.local.is_some() {
                            lang.text("Локальный граф", "Local graph")
                        } else {
                            lang.text("Граф", "Graph")
                        }
                        .into(),
                        place.as_ref().map(|p| p.visual),
                    ),
                };
                let pinned = match entry {
                    Closed::File(_, p) => Some(p.file_pinned),
                    Closed::Page { state, .. } => Some(state.pinned),
                    Closed::Graph(g, _) => Some(g.tab_pinned),
                    _ => None,
                };
                let file = match entry {
                    Closed::File(view, _) => Some(view.as_ref()),
                    _ => None,
                };
                let (detail, position) = if let Some(FileView::Pdf(pdf)) = file {
                    (
                        format!("PDF · {} {}", lang.text("стр.", "p."), pdf.page),
                        Some(json!({"page":pdf.page,"zoom":pdf.zoom})),
                    )
                } else if let Some(FileView::Board(board)) = file {
                    (
                        format!("{detail} · {:.0}%", board.zoom * 100.),
                        Some(json!({"zoom":board.zoom,"pan":board.pan})),
                    )
                } else if let Closed::Page {
                    state,
                    suspended,
                    remember,
                    ..
                } = entry
                {
                    (
                        detail,
                        Some(json!({"suspended":suspended,"fragment":state.video_time,
                        "remembered":remember})),
                    )
                } else if let Some(FileView::Base(base)) = file {
                    (
                        match &base.view_name {
                            Some(name) => format!("{detail} · {name}"),
                            None => format!(
                                "{} · {} {}",
                                detail,
                                lang.text("Вид", "View"),
                                base.view.saturating_add(1)
                            ),
                        },
                        Some(json!({"viewIndex":base.view, "viewName":base.view_name})),
                    )
                } else {
                    (detail, None)
                };
                let preview = match file {
                    Some(FileView::Board(board)) => {
                        Some(vault::PreviewTarget::File(board.path.clone(), None))
                    }
                    Some(FileView::Pdf(pdf)) => {
                        Some(vault::PreviewTarget::PdfPage(pdf.path.clone(), pdf.page))
                    }
                    Some(FileView::Base(base)) => Some(vault::PreviewTarget::BaseView(
                        base.path.clone(),
                        base.view,
                        base.view_name.clone(),
                    )),
                    None => match entry {
                        Closed::Page { state, .. } => self.v.page_preview_target(state),
                        _ => None,
                    },
                };
                let row = Row {
                    preview,
                    kind,
                    path,
                    detail,
                    position,
                    pinned,
                    reading: None,
                    visual,
                };
                match entry {
                    Closed::File(_, place)
                    | Closed::Graph(_, Some(place))
                    | Closed::Page { place, .. } => row.with_place(self, place),
                    _ => row,
                }
            })
            .collect();
        List::new(id, self.closed_epoch, rows, self)
    }

    pub(crate) fn closed_menu_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let lang = self.appearance.language;
        let light = self.appearance.light;
        let title = lang.text("Недавно закрытые вкладки", "Recently closed tabs");
        Button::new("closed-tabs")
            .ghost()
            .compact()
            .w(px(28.))
            .child(self.glyph(Icon::Reopen, 16.))
            .tooltip(title)
            .accessibility_label(title)
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, w, cx| {
                let Some(desk) = weak.upgrade() else {
                    return menu;
                };
                let list = desk.read(cx).closed_list(desk.entity_id());
                let weak = weak.clone();
                list.menu(menu, lang, light, w, cx, move |action, token, w, cx| {
                    let _ = weak.update(cx, |d, cx| {
                        if d.closed_list(cx.entity_id()).matches(token)
                            && !d.jump_busy(cx)
                            && !d.mcp_dialog_open()
                        {
                            match action {
                                Action::Preview(target) => {
                                    let _ = d.preview_visit(target, None, w, cx);
                                }
                                Action::Restore(index) => {
                                    d.restore_closed(index, true, w, cx);
                                }
                                Action::Forget(index) => {
                                    forget(&mut d.closed, &mut d.closed_epoch, index);
                                    cx.notify();
                                }
                                Action::Read(_) => unreachable!(),
                            }
                        } else {
                            d.status =
                                "Список изменился или открыто другое окно. Повторите выбор".into();
                            cx.notify();
                        }
                    });
                })
            })
    }
    pub(crate) fn mcp_closed(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        match self.closed_list(cx.entity_id()).action(name, a)? {
            Action::Read(v) => Ok(v),
            Action::Preview(target) => self.preview_visit(target, None, w, cx),
            Action::Forget(index) => {
                if self.jump_busy(cx)
                    || self.mcp_dialog_open()
                    || cx.has_active_drag()
                    || self.file_host.is_some()
                {
                    return Err("Finish current operation first");
                }
                let removed = forget(&mut self.closed, &mut self.closed_epoch, index);
                cx.notify();
                Ok(json!({"removed":removed,"remaining":self.closed.len()}))
            }
            Action::Restore(index) => {
                if self.jump_busy(cx)
                    || self.mcp_dialog_open()
                    || cx.has_active_drag()
                    || self.file_host.is_some()
                {
                    return Err("Finish current operation first");
                }
                let accepted = self.restore_closed(index, true, w, cx);
                Ok(json!({"dispatched":accepted}))
            }
        }
    }
}
