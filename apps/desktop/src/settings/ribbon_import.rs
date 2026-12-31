use super::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq)]
struct State {
    order: Vec<String>,
    hidden: BTreeSet<String>,
}
impl State {
    fn new(order: &[String], hidden: &BTreeSet<String>) -> Self {
        let order = ribbon::ordered_items(order)
            .iter()
            .map(|item| item.command.id.to_owned())
            .collect();
        Self {
            order,
            hidden: hidden.clone(),
        }
    }
    fn read(d: &Desk) -> Vec<Self> {
        let mut states = vec![Self::new(
            &d.workspace.ribbon_order,
            &d.workspace.ribbon_hidden,
        )];
        if let Some(layout) = &d.layout_ribbon {
            states.push(Self::new(&layout.order, &layout.hidden));
        }
        states
    }
}

#[derive(Clone)]
pub(super) struct Plan {
    session: Arc<()>,
    before: Vec<State>,
    after: Vec<Vec<String>>,
    buttons: Vec<(&'static str, bool)>,
    selected: Vec<bool>,
    pub(super) ignored: usize,
}

impl Plan {
    pub(super) fn build(d: &Desk, source: &str) -> Result<Self, &'static str> {
        if d.v.name().is_none() {
            return Err("Open a vault first");
        }
        let data = vault::ribbon_import::RibbonImport::parse(source)
            .ok_or("Expected left-ribbon or workspace JSON with supported hiddenItems")?;
        let before = State::read(d);
        let after = before.iter().map(|s| data.reorder(&s.order)).collect();
        let mut plan = Self {
            session: d.vault_session.clone(),
            before,
            after,
            ignored: data.ignored,
            selected: vec![false; data.buttons.len() + 1],
            buttons: data.buttons,
        };
        plan.select_all(true);
        Ok(plan)
    }

    fn selectable(&self, i: usize) -> bool {
        if i == 0 {
            self.before
                .iter()
                .zip(&self.after)
                .any(|(s, a)| &s.order != a)
        } else {
            self.buttons.get(i - 1).is_some_and(|(id, hidden)| {
                self.before
                    .iter()
                    .any(|s| s.hidden.contains(*id) != *hidden)
            })
        }
    }

    pub(super) fn set_row(&mut self, i: usize, selected: bool) -> Result<(), &'static str> {
        if !self.selectable(i) {
            return Err("No such ribbon change");
        }
        self.selected[i] = selected;
        Ok(())
    }

    pub(super) fn select_all(&mut self, value: bool) {
        for i in 0..self.selected.len() {
            self.selected[i] = value && self.selectable(i);
        }
    }

    pub(super) fn count(&self) -> usize {
        self.selected.iter().filter(|v| **v).count()
    }

    pub(super) fn token(&self) -> String {
        crate::mcp_session::digest_hex(&format!(
            "ribbon/{:p}/{:?}/{:?}/{:?}/{:?}/{}",
            Arc::as_ptr(&self.session),
            self.before,
            self.after,
            self.buttons,
            self.selected,
            self.ignored
        ))
    }

    pub(super) fn rows(&self) -> Vec<Value> {
        (0..self.selected.len())
            .map(|i| {
                let states = self
                    .before
                    .iter()
                    .enumerate()
                    .map(|(n, s)| {
                        let scope = if n == 0 { "vault" } else { "layout" };
                        if i == 0 {
                            json!({"scope":scope,"before":s.order,"after":self.after[n]})
                        } else {
                            let (id, hidden) = self.buttons[i - 1];
                            json!({"scope":scope,"before":!s.hidden.contains(id),"after":!hidden})
                        }
                    })
                    .collect::<Vec<_>>();
                json!({"setting":if i==0 {"order"} else {"visible"},
                "id":i.checked_sub(1).map(|j|self.buttons[j].0),"states":states,
                "selected":self.selected[i],"selectable":self.selectable(i)})
            })
            .collect()
    }

    fn update(&self, n: usize, order: &mut Vec<String>, hidden: &mut BTreeSet<String>) {
        if self.selected[0] && self.before[n].order != self.after[n] {
            order.retain(|id| !self.after[n].contains(id));
            order.extend(self.after[n].iter().cloned());
        }
        for (&(id, hide), &use_row) in self.buttons.iter().zip(&self.selected[1..]) {
            if use_row {
                if hide {
                    hidden.insert(id.into());
                } else {
                    hidden.remove(id);
                }
            }
        }
    }

    pub(super) fn commit(
        &self,
        d: &mut Desk,
        cx: &mut Context<Desk>,
    ) -> Result<usize, &'static str> {
        if !Arc::ptr_eq(&self.session, &d.vault_session)
            || self.count() == 0
            || d.v.name().is_none()
            || self.before != State::read(d)
            || d.picker.is_some()
            || d.review.is_some()
            || d.move_progress.is_some()
            || d.recovery_in_progress()
            || cx.has_active_drag()
        {
            return Err("Ribbon unavailable or changed. Review again");
        }
        let mut next = d.workspace.clone();
        self.update(0, &mut next.ribbon_order, &mut next.ribbon_hidden);
        if next != d.workspace {
            d.v.save_workspace(&d.workspace, &next)
                .map_err(|_| "Could not save ribbon")?;
            d.workspace = next;
        }
        if let Some(layout) = &mut d.layout_ribbon {
            self.update(1, &mut layout.order, &mut layout.hidden);
        }
        cx.notify();
        Ok(self.count())
    }
}

impl Preferences {
    pub(super) fn ribbon_import_panel(&self, bg: Rgba, muted: Rgba, cx: &Context<Self>) -> Div {
        let l = self.language;
        let button = |i: usize, title: String| {
            div()
                .id(("ribbon-import", i))
                .role(Role::Button)
                .aria_label(title.clone())
                .tab_index(0)
                .focus_visible(|b| b.underline())
                .cursor_pointer()
                .rounded_md()
                .bg(bg)
                .px_2()
                .py_1()
                .child(title)
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .py_2()
            .border_b_1()
            .border_color(bg);
        let Some(plan) = &self.ribbon_import else {
            return panel.child(button(0, l.text("Импортировать ленту из буфера обмена…",
                "Import ribbon from clipboard…").into()).on_click(cx.listener(|s,_,_,cx| {
                let plan = cx.read_from_clipboard().and_then(|item| item.text()).and_then(|text| {
                    let owner = s.desk.upgrade()?;
                    Plan::build(owner.read(cx), &text).ok()
                });
                s.error = if plan.is_none() {
                    s.language.text("Нужен JSON ленты до 64 КиБ с известными кнопками без повторов.",
                        "Expected ribbon JSON up to 64 KiB with recognized buttons and no duplicates.").into()
                } else { String::new() };
                s.ribbon_import = plan;
                cx.notify();
            }))).child(div().text_xs().text_color(muted).child(l.text(
                "Скопируйте объект left-ribbon с полем hiddenItems из копии workspace.json.",
                "Copy the left-ribbon object containing hiddenItems from a copy of workspace.json.")));
        };
        let title = |id: &str| {
            hotkeys::COMMANDS
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.title_in(l).to_string())
                .unwrap_or_else(|| id.to_string())
        };
        let order = |ids: &[String]| {
            ids.iter()
                .map(|id| title(id))
                .collect::<Vec<_>>()
                .join(" → ")
        };
        panel = panel.child(format!(
            "{} {} · {} {}",
            l.text("Выбрано", "Selected"),
            plan.count(),
            l.text("Пропущено", "Skipped"),
            plan.ignored
        ));
        let stamp = plan.token();
        for (i, &selected) in plan.selected.iter().enumerate() {
            let label = if i == 0 {
                l.text("Порядок кнопок", "Button order").into()
            } else {
                title(plan.buttons[i - 1].0)
            };
            if plan.selectable(i) {
                let guard = stamp.clone();
                panel = panel.child(
                    button(
                        i + 1,
                        format!("{} {label}", if selected { "☑" } else { "☐" }),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(p) = &mut s.ribbon_import
                            && p.token() == guard
                        {
                            let _ = p.set_row(i, !selected);
                            cx.notify();
                        }
                    })),
                );
            } else {
                panel = panel.child(div().text_color(muted).child(label));
            }
            for (n, state) in plan.before.iter().enumerate() {
                let scope = if n == 0 {
                    l.text("Хранилище", "Vault")
                } else {
                    l.text("Раскладка", "Layout")
                };
                let detail = if i == 0 {
                    let old = order(&state.order);
                    if state.order == plan.after[n] {
                        format!("{scope} · {old}")
                    } else {
                        format!(
                            "{scope} · {old}\n{} · {}",
                            l.text("Новый порядок", "New order"),
                            order(&plan.after[n])
                        )
                    }
                } else {
                    let (id, hidden) = plan.buttons[i - 1];
                    let show = |hide| {
                        if hide {
                            l.text("скрыта", "hidden")
                        } else {
                            l.text("показана", "shown")
                        }
                    };
                    format!(
                        "{scope} · {} → {}",
                        show(state.hidden.contains(id)),
                        show(hidden)
                    )
                };
                panel = panel.child(div().text_xs().text_color(muted).child(detail));
            }
        }
        let mut actions = div().flex().flex_wrap().gap_2();
        for (i, label, value) in [
            (50, l.text("Выбрать всё", "Select all"), true),
            (51, l.text("Снять выбор", "Deselect all"), false),
        ] {
            let guard = stamp.clone();
            actions = actions.child(button(i, label.into()).on_click(cx.listener(
                move |s, _, _, cx| {
                    if let Some(p) = &mut s.ribbon_import
                        && p.token() == guard
                    {
                        p.select_all(value);
                        cx.notify();
                    }
                },
            )));
        }
        if plan.count() > 0 {
            actions = actions.child(button(52, l.text("Применить", "Apply").into()).on_click(
                cx.listener(move |s, _, _, cx| {
                    let Some(plan) = s.ribbon_import.as_ref().filter(|p| p.token() == stamp) else {
                        return;
                    };
                    let Some(owner) = s.desk.upgrade() else {
                        return;
                    };
                    if owner.update(cx, |d, cx| plan.commit(d, cx)).is_ok() {
                        s.ribbon_import = None;
                        s.error.clear();
                    } else {
                        s.error = s
                            .language
                            .text(
                                "Не удалось применить ленту. Повторите просмотр.",
                                "Could not apply ribbon. Review again.",
                            )
                            .into();
                    }
                    cx.notify();
                }),
            ));
        }
        panel.child(
            actions.child(
                button(53, l.text("Отмена", "Cancel").into()).on_click(cx.listener(
                    |s, _, _, cx| {
                        s.ribbon_import = None;
                        s.error.clear();
                        cx.notify();
                    },
                )),
            ),
        )
    }
}
