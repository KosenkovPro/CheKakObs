use super::*;
type Location = Option<(Host, usize)>;
pub(super) type Board<'a> = (&'a View, Location);

fn source<'a>(
    view: &'a View,
    doc: &Document,
    owner: Option<&'a embedded::RangeOwner>,
) -> vault::Result<&'a str> {
    if doc.file_revision().is_some() {
        Ok(&view.path)
    } else {
        Ok(&owner.ok_or("Откройте заметку")?.origin)
    }
}

#[derive(Clone)]
struct CardDrag {
    generation: std::sync::Weak<()>,
    row: usize,
    choice: usize,
    path: String,
}

impl Render for CardDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.path.clone())
    }
}

pub(super) fn drop_zone(
    entry: Stateful<Div>,
    (view, at): Board<'_>,
    choice: usize,
    desk: &Desk,
    cx: &Context<Desk>,
) -> Stateful<Div> {
    let generation = Arc::downgrade(&view.generation);
    let over = generation.clone();
    let accent = desk.accent();
    entry
        .drag_over::<CardDrag>(move |d, source, _, _| {
            if source.generation.ptr_eq(&over) && source.choice != choice {
                d.bg(accent.opacity(0.25))
            } else {
                d
            }
        })
        .on_drop(cx.listener(move |_, source: &CardDrag, w, cx| {
            cx.stop_propagation();
            if !source.generation.ptr_eq(&generation) || source.choice == choice {
                return;
            }
            let source = source.clone();
            let this = cx.weak_entity();
            w.defer(cx, move |w, cx| {
                let _ = this.update(cx, |desk, cx| {
                    let Some(v) = desk.panel_mut(at, &source.generation) else {
                        return;
                    };
                    if !v.mcp_idle() || v.source || v.selection.is_some() || v.row_writes.pending()
                    {
                        return;
                    }
                    let Some(table) = v
                        .data
                        .as_ref()
                        .and_then(|d| d.as_ref().ok())
                        .and_then(|doc| doc.table.as_ref().ok())
                    else {
                        return;
                    };
                    if table.row_group_choice(source.row) != Some(source.choice)
                        || v.folds.hidden(table, source.row)
                        || table.rows[source.row].path != source.path
                    {
                        return;
                    }
                    if table.kanban_folder() {
                        if let Err(message) =
                            desk.move_folder_card(at, source.row, &source.path, choice, w, cx)
                        {
                            desk.status = message;
                            cx.notify();
                        }
                    } else if at.is_some()
                        || table.list_lane(choice)
                        || table.list_lane(source.choice)
                    {
                        desk.preview_lane_move(at, source.row, choice, w, cx);
                    } else {
                        desk.begin_base_cell_at(
                            &source.generation,
                            source.row,
                            cell::Target::Lane(choice),
                            &source.path,
                            None,
                            w,
                            cx,
                        );
                    }
                });
            });
        }))
}

#[derive(Clone, Copy)]
pub(super) enum CreateAt {
    Header,
    Bottom,
}

pub(super) fn card(
    entry: Stateful<Div>,
    (view, at): Board<'_>,
    table: &vault::bases::Table,
    row: usize,
    desk: &Desk,
    cx: &Context<Desk>,
) -> Stateful<Div> {
    let Some(choice) = table.row_group_choice(row) else {
        return entry;
    };
    let entry = drop_zone(entry, (view, at), choice, desk, cx);
    let path = &table.rows[row].path;
    if !(desk.v.contains_note(path) || (table.kanban_folder() && desk.v.movable_entry(path))) {
        return entry;
    }
    let drag = CardDrag {
        generation: Arc::downgrade(&view.generation),
        row,
        choice,
        path: path.clone(),
    };
    entry.on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
}

use serde_json::{Value, json};
use std::sync::Weak;
use vault::bases::KanbanCard;

enum Target {
    Lane(usize),
    Item {
        name: Option<String>,
        content: String,
    },
}

impl Target {
    fn blank() -> Self {
        Self::Item {
            name: None,
            content: String::new(),
        }
    }
}

pub(crate) struct CardPlan {
    card: KanbanCard,
    generation: Weak<()>,
    target: Target,
    token: String,
    at: Location,
    owner: Option<embedded::RangeOwner>,
}

impl Desk {
    fn plan_card(
        &self,
        at: Location,
        generation: &Weak<()>,
        target: &Target,
        cx: &App,
    ) -> vault::Result<KanbanCard> {
        if self.jump_busy(cx)
            || self.mcp_dialog_open()
            || self.deleting.is_some()
            || self.rename.is_some()
        {
            return Err("Завершите текущую операцию".into());
        }
        let (view, owner) = self.range_view(at, cx)?;
        let view = Some(view)
            .filter(|v| {
                generation.ptr_eq(&Arc::downgrade(&v.generation))
                    && v.mcp_idle()
                    && !v.interrupted_range
                    && !v.source
                    && v.selection.is_none()
                    && !v.row_writes.pending()
                    && self.workspace.bases
            })
            .ok_or("Обновите доску")?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Доска недоступна")?;
        let base = source(view, doc, owner.as_ref())?;
        let mut card = match target {
            Target::Lane(choice) => self.v.plan_kanban_card_localized(
                base,
                doc,
                *choice,
                &self.workspace,
                self.appearance.language,
            )?,
            Target::Item { name, content } => self.v.plan_base_item(
                base,
                (doc, view.index),
                &self.workspace,
                self.appearance.language,
                name.as_deref(),
                content,
            )?,
        };
        if let Some(owner) = owner {
            card.bind_route(&owner.route);
        }
        Ok(card)
    }

    fn insert_card(&mut self, card: &KanbanCard, cx: &mut Context<Self>) -> vault::Result<()> {
        if self.wait_for_recovery(cx)
            || self.jump_busy(cx)
            || self.deleting.is_some()
            || self.rename.is_some()
            || !self.workspace.bases
            || self.tabs.iter().any(|t| t.n.path == card.path())
        {
            return Err("Завершите текущую операцию".into());
        }
        Arc::make_mut(&mut self.v).create_kanban_card(card)?;
        for (i, _) in card.path().match_indices('/') {
            self.collapsed.remove(&card.path()[..=i]);
        }
        self.refresh(cx);
        self.after_notes_changed([card.path().to_owned()].into(), cx);
        Ok(())
    }

    fn commit_card(
        &mut self,
        card: &KanbanCard,
        at: Location,
        generation: &Weak<()>,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if let Some(host) = &self.file_host {
            let owner = host.owner_desk(cx).ok_or("Основное окно недоступно")?;
            self.v = owner.update(cx, |desk, cx| -> vault::Result<_> {
                if desk.workspace.new_note_folder != self.workspace.new_note_folder
                    || desk.workspace.properties != self.workspace.properties
                    || desk.workspace.property_types != self.workspace.property_types
                {
                    return Err("Настройки изменились".into());
                }
                desk.insert_card(card, cx)?;
                Ok(desk.v.clone())
            })?;
        } else {
            self.insert_card(card, cx)?;
        }
        if let Some(at) = at {
            if let Some(v) = self.panel_mut(Some(at), generation) {
                let index = v.index;
                self.inline_reload(at, generation, Some(index), cx);
            }
        } else {
            let _ = self.refresh_base_view(generation, cx);
        }
        Ok(())
    }

    pub(super) fn card_button(
        &self,
        (view, at): Board<'_>,
        choice: usize,
        position: CreateAt,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let generation = Arc::downgrade(&view.generation);
        let label = self
            .appearance
            .language
            .text("Создать заметку в колонке", "Create note in column");
        let hover = self.chrome_hover();
        let (id, caption) = match position {
            CreateAt::Header => ("new-kanban-card", "＋"),
            CreateAt::Bottom => (
                "new-kanban-card-bottom",
                self.appearance.language.text("＋ Создать", "＋ New"),
            ),
        };
        div()
            .id((id, choice))
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .flex_none()
            .rounded_md()
            .px_1()
            .hover(move |d| d.bg(hover))
            .when(matches!(position, CreateAt::Bottom), |d| {
                d.w_full()
                    .py_1()
                    .px_2()
                    .text_sm()
                    .text_color(self.muted_text())
            })
            .child(caption)
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label).build(w, cx))
            .on_click(cx.listener(move |desk, _, w, cx| {
                cx.stop_propagation();
                let result = desk
                    .plan_card(at, &generation, &Target::Lane(choice), cx)
                    .and_then(|card| {
                        desk.commit_card(&card, at, &generation, cx)?;
                        Ok(card.path().to_owned())
                    });
                match result {
                    Ok(path) => {
                        if let Some(host) = &desk.file_host {
                            host.with_owner(move |s, w, cx| s.edit_note(path, w, cx), cx);
                        } else {
                            desk.edit_note(path, w, cx);
                        }
                    }
                    Err(error) => desk.status = error,
                }
                cx.notify();
            }))
    }

    pub(crate) fn mcp_plan_card(
        &self,
        a: &Value,
        cx: &App,
    ) -> Result<(CardPlan, Value), &'static str> {
        let item = a["operation"] == "createItem";
        if item {
            mcp_session::check_parameters(a, &["name", "content", "embedRow", "ownerRevision"])?;
        } else {
            mcp_session::check_parameters(a, &["index", "laneJson", "embedRow", "ownerRevision"])?;
        }
        let at = self.mcp_range_location(a, cx)?;
        let (view, owner) = self.range_view(at, cx).map_err(|_| "Refresh the board")?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Board unavailable")?;
        if at.is_none() {
            self.mcp_base_context(a)?;
        }
        let generation = Arc::downgrade(&view.generation);
        let target = if item {
            let string = |key: &str| {
                a.get(key)
                    .map(|v| v.as_str().map(str::to_owned).ok_or("Expected string"))
                    .transpose()
            };
            Target::Item {
                name: string("name")?,
                content: string("content")?.unwrap_or_default(),
            }
        } else {
            Target::Lane(expected_lane(doc, a, "index")?)
        };
        let card = self
            .plan_card(at, &generation, &target, cx)
            .map_err(|_| "Cannot create this card")?;
        let review = json!({"request":a,"create":card.path(),"text":card.text(),"partialFilters":card.partial_filters()});
        Ok((
            CardPlan {
                card,
                at,
                owner,
                generation,
                target,
                token: a["token"].as_str().ok_or("Missing token")?.into(),
            },
            review,
        ))
    }

    pub(crate) fn mcp_commit_card(
        &mut self,
        path: &str,
        p: CardPlan,
        cx: &mut Context<Self>,
    ) -> Result<String, &'static str> {
        let (view, owner) = self.range_view(p.at, cx).map_err(|_| "Refresh the board")?;
        let revision = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|doc| doc.file_revision())
            .unwrap_or_default();
        if owner != p.owner
            || view.mcp_token(revision) != p.token
            || owner.as_ref().map_or(&view.path, |o| &o.path) != path
        {
            return Err("Board changed. Plan again");
        }
        let current = self
            .plan_card(p.at, &p.generation, &p.target, cx)
            .map_err(|_| "Card unavailable")?;
        if current != p.card {
            return Err("Destination or property changed. Plan again");
        }
        self.commit_card(&current, p.at, &p.generation, cx)
            .map_err(|_| "Check destination before retrying")?;
        Ok(current.path().into())
    }
}

pub(super) fn expected_lane(doc: &Document, a: &Value, key: &str) -> Result<usize, &'static str> {
    let choice = a[key]
        .as_u64()
        .and_then(|i| usize::try_from(i).ok())
        .ok_or("Missing lane index")?;
    let value: Value = serde_json::from_str(a["laneJson"].as_str().ok_or("Supply laneJson")?)
        .map_err(|_| "Invalid laneJson")?;
    if doc.lane_value(choice).ok() != Some(&value) {
        return Err("Lane changed. Refresh groupChoices");
    }
    Ok(choice)
}

impl Desk {
    pub(crate) fn mcp_list_move(&self, a: &Value) -> Result<bool, &'static str> {
        let (doc, _) = self.mcp_base_context(a)?;
        let table = doc.table.as_ref().map_err(|_| "Board unavailable")?;
        let row = a["row"].as_u64().ok_or("Missing card row")? as usize;
        let source = table.row_group_choice(row).ok_or("Missing source column")?;
        let target = expected_lane(doc, a, "lane")?;
        Ok(table.list_lane(source) || table.list_lane(target))
    }

    pub(super) fn move_folder_card(
        &mut self,
        at: Location,
        row: usize,
        path: &str,
        choice: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<String> {
        let (view, owner) = self.range_view(at, cx)?;
        let view = Some(view)
            .filter(|v| {
                self.workspace.bases
                    && v.mcp_idle()
                    && !v.source
                    && v.selection.is_none()
                    && !v.row_writes.pending()
            })
            .ok_or("Обновите доску")?;
        let doc = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .ok_or("Доска недоступна")?;
        let mut request = self.v.kanban_move_request(
            source(view, doc, owner.as_ref())?,
            doc,
            row,
            path,
            choice,
        )?;
        if let Some(owner) = owner {
            request.bind_route(&owner.route);
        }
        let dest = request.destination().to_owned();
        if let Some(host) = &self.file_host {
            host.with_owner(
                move |desk, w, cx| {
                    if desk.review_kanban_move(request, w, cx) {
                        w.activate_window();
                    } else {
                        desk.status = "Не удалось начать перенос карточки".into();
                        cx.notify();
                    }
                },
                cx,
            );
        } else if !self.review_kanban_move(request, w, cx) {
            return Err("Не удалось начать перенос карточки".into());
        }
        Ok(dest)
    }
}

impl Desk {
    pub(super) fn base_item_button(
        &self,
        view: &View,
        at: Location,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let generation = Arc::downgrade(&view.generation);
        let label = self
            .appearance
            .language
            .text("Создать заметку по фильтрам", "New note from filters");
        self.base_icon(div().id("new-base-item"), Icon::Add, label)
            .on_click(cx.listener(move |desk, _, w, cx| {
                cx.stop_propagation();
                match desk.plan_card(at, &generation, &Target::blank(), cx) {
                    Ok(card) => {
                        if let Some(v) = desk.panel_mut(at, &generation) {
                            v.item_review = Some(std::rc::Rc::new(card));
                            if at.is_some() {
                                v.history_focus
                                    .get_or_insert_with(|| cx.focus_handle())
                                    .focus(w, cx);
                            } else {
                                desk.view_focus.focus(w, cx);
                            }
                        }
                    }
                    Err(error) => desk.status = error,
                }
                cx.notify();
            }))
    }

    pub(super) fn base_item_review(
        &self,
        view: &View,
        at: Location,
        item: &std::rc::Rc<KanbanCard>,
        cx: &Context<Self>,
    ) -> Div {
        use std::rc::Rc;
        let lang = self.appearance.language;
        let mut actions = div().flex().flex_none().items_center().gap_2();
        for (confirm, id, label) in [
            (
                true,
                "base-item-confirm",
                lang.text("Создать и открыть", "Create and open"),
            ),
            (false, "base-item-cancel", lang.text("Отмена", "Cancel")),
        ] {
            let item = item.clone();
            let generation = Arc::downgrade(&view.generation);
            let hover = self.chrome_hover();
            actions = actions.child(
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label)
                    .px_2()
                    .py_1()
                    .cursor_pointer()
                    .rounded_md()
                    .text_color(if confirm {
                        self.accent()
                    } else {
                        self.muted_text()
                    })
                    .hover(move |d| d.bg(hover))
                    .child(label)
                    .on_click(cx.listener(move |desk, _, w, cx| {
                        cx.stop_propagation();
                        let Some(v) = desk.panel_mut(at, &generation) else {
                            return;
                        };
                        if !v.item_review.as_ref().is_some_and(|p| Rc::ptr_eq(p, &item)) {
                            return;
                        }
                        v.item_review = None;
                        if confirm {
                            let result = desk
                                .plan_card(at, &generation, &Target::blank(), cx)
                                .and_then(|current| {
                                    if current != *item {
                                        return Err(lang
                                            .text(
                                                "Данные изменились. Повторите создание",
                                                "Data changed. Review again",
                                            )
                                            .into());
                                    }
                                    desk.commit_card(&current, at, &generation, cx)
                                });
                            match result {
                                Ok(()) => {
                                    let path = item.path().to_owned();
                                    if let Some(host) = &desk.file_host {
                                        host.with_owner(
                                            move |s, w, cx| s.edit_note(path, w, cx),
                                            cx,
                                        );
                                    } else {
                                        desk.edit_note(path, w, cx);
                                    }
                                }
                                Err(e) => desk.status = e,
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        let mut body = div()
            .id("base-item-preview")
            .overflow_scroll()
            .flex_1()
            .min_h_0()
            .text_sm()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(item.path().to_owned()),
            );
        if item.partial_filters() {
            body = body.child(div().py_2().child(lang.text(
                "Перенесены только простые условия. Заметка может не попасть в представление.",
                "Only simple filters were applied. The note may not appear in this view.",
            )));
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .p_2()
            .gap_2()
            .child(lang.text("Новая заметка", "New note"))
            .child(body.child(div().py_2().child(item.text().to_owned())))
            .child(actions)
    }
}
