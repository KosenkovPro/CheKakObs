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
}
impl Row {
    pub fn note(v: &View, visual: usize) -> Self {
        Self {
            kind: "note",
            path: Some(v.path.clone()),
            detail: if v.reading == Some(true) {
                "Чтение"
            } else {
                "Правка"
            }
            .into(),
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
            path: None,
            detail: "Новая вкладка".into(),
            pinned: None,
            reading: None,
            visual: Some(visual),
        };
        if let Some(l) = link {
            row.kind = "linked";
            row.path = Some(l.path(d).to_owned());
            row.detail = "Связанный вид".into();
            row.pinned = Some(l.pinned.get());
        } else if let Some(q) = quick
            && !q.borrow().query.is_empty()
        {
            row.kind = "search";
            row.detail = format!("Поиск · {}", q.borrow().query);
        }
        row
    }
    fn value(&self, index: usize) -> Value {
        json!({"index":index,"kind":self.kind,"path":self.path,"label":self.detail,"pinned":self.pinned,"reading":self.reading,"slot":self.visual})
    }
}
pub(crate) struct List {
    rows: Vec<Row>,
    token: String,
}
pub(crate) enum Action {
    Read(Value),
    Restore(usize),
}
impl List {
    pub fn new(id: EntityId, epoch: u64, rows: Vec<Row>) -> Self {
        let token = digest_hex(
            &json!([
                format!("{id:?}"),
                epoch,
                rows.iter()
                    .enumerate()
                    .map(|(i, r)| r.value(i))
                    .collect::<Vec<_>>()
            ])
            .to_string(),
        );
        Self { rows, token }
    }
    pub fn action(&self, name: &str, a: &Value) -> Result<Action, &'static str> {
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (name == "desktop_reopen"
            || offset > 0
            || a.get("itemOffset").is_some()
            || a.get("token").is_some())
            && a["token"] != self.token
        {
            return Err("Closed tabs changed. Refresh desktop_closed_tabs.");
        }
        if name == "desktop_reopen" {
            let i = a["index"].as_u64().ok_or("Specify index")? as usize;
            let row = self.rows.get(i).ok_or("Invalid closed tab index")?;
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
        select: impl Fn(usize, &str, &mut Window, &mut App) + Clone + 'static,
    ) -> PopupMenu {
        if self.rows.is_empty() {
            return menu.label("Нет закрытых вкладок");
        }
        menu = menu
            .min_w(px(230.))
            .max_w(px(480.))
            .max_h(px(420.))
            .scrollable(true)
            .label("Недавно закрытые вкладки");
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
            let mut title = title.to_owned();
            if row.pinned == Some(true) {
                title.insert_str(0, "◆ ")
            }
            let details = if let Some(path) = row.path {
                if let Some((folder, _)) = path.rsplit_once('/') {
                    format!("{} · {folder}", row.detail)
                } else {
                    row.detail
                }
            } else {
                String::new()
            };
            let label = format!("{title} {details}");
            let hint = label.clone();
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
                        .child(div().min_w_0().flex_1().truncate().child(title.clone()))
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
                .on_click(move |_, w, cx| select(i, &token, w, cx)),
            );
        }
        menu
    }
    pub fn matches(&self, token: &str) -> bool {
        self.token == token
    }
}

impl Desk {
    fn closed_list(&self, id: EntityId) -> List {
        let rows = self
            .closed
            .iter()
            .rev()
            .map(|entry| {
                let (kind, path, detail, visual) = match entry {
                    Closed::Blank(l, p, q) => {
                        return Row::blank(self, l.as_deref(), q.as_ref(), p.visual);
                    }
                    Closed::Note(v, p) => return Row::note(v, p.visual),
                    Closed::File(v, p) => {
                        let (kind, title) = match v {
                            FileView::Board(_) => ("canvas", "Холст"),
                            FileView::Base(_) => ("base", "База"),
                            FileView::Pdf(_) => ("pdf", "PDF"),
                        };
                        (
                            kind,
                            Some(v.path().to_owned()),
                            title.to_owned(),
                            Some(p.visual),
                        )
                    }
                    Closed::Web(url) => ("web", None, url.clone(), None),
                    Closed::Video(path, time) => (
                        "video",
                        Some(path.clone()),
                        format!("Видео · {}", time.range_label()),
                        None,
                    ),
                    Closed::Graph(g) => (
                        "graph",
                        g.options.local.clone(),
                        if g.options.local.is_some() {
                            "Локальный граф"
                        } else {
                            "Граф"
                        }
                        .into(),
                        None,
                    ),
                };
                Row {
                    kind,
                    path,
                    detail,
                    pinned: None,
                    reading: None,
                    visual,
                }
            })
            .collect();
        List::new(id, self.closed_epoch, rows)
    }

    pub(crate) fn closed_menu_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        Button::new("closed-tabs")
            .ghost()
            .compact()
            .w(px(28.))
            .child(self.glyph(Icon::Reopen, 16.))
            .tooltip("Недавно закрытые вкладки")
            .accessibility_label("Недавно закрытые вкладки")
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, cx| {
                let Some(desk) = weak.upgrade() else {
                    return menu;
                };
                let list = desk.read(cx).closed_list(desk.entity_id());
                let weak = weak.clone();
                list.menu(menu, move |index, token, w, cx| {
                    let _ = weak.update(cx, |d, cx| {
                        if d.closed_list(cx.entity_id()).matches(token)
                            && !d.jump_busy(cx)
                            && !d.mcp_dialog_open()
                        {
                            d.restore_closed(index, true, w, cx);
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
