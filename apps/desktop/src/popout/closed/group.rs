use super::*;
use crate::popout::palette::Target;
use gpui_component::menu::PopupMenu;
use std::collections::{HashMap, HashSet};

use crate::tab_search::Side;

#[derive(PartialEq, Eq)]
struct Strip(Vec<(Target, bool)>, Vec<linked::SlotIdentity>);

impl Strip {
    fn capture(d: &Desk, h: AnyWindowHandle) -> Self {
        let notes = d.window_tabs(h);
        let blanks = d.window_blanks.get(&h.window_id()).map_or(0, Vec::len);
        let row = d.window_rows.get(&h.window_id());
        Self(
            (0..notes.len() + blanks)
                .map(|pos| {
                    let index = row.map_or(pos, |r| r.slots.logical(pos, notes.len(), 0));
                    match notes.get(index) {
                        Some(t) => (Target::Editor(t.e.entity_id()), t.window_pinned()),
                        None => {
                            let slot = index - notes.len();
                            let pinned = row
                                .and_then(|r| r.links.get(&slot))
                                .is_some_and(|l| l.pinned.get());
                            (Target::Blank(slot), pinned)
                        }
                    }
                })
                .collect(),
            (0..blanks)
                .map(|i| linked::SlotIdentity::detached(d, h, i))
                .collect(),
        )
    }

    fn targets(&self, anchor: Target, side: Side) -> impl Iterator<Item = (usize, Target)> + '_ {
        let pivot = self.0.iter().position(|&(t, _)| t == anchor);
        self.0
            .iter()
            .copied()
            .enumerate()
            .filter_map(move |(pos, (target, pinned))| {
                let pivot = pivot?;
                let include = side.includes(pos, pivot);
                (include && !pinned).then_some((pos, target))
            })
    }
}

pub(in crate::popout) fn available(
    d: &Desk,
    h: AnyWindowHandle,
    anchor: Target,
    side: Side,
) -> bool {
    Strip::capture(d, h).targets(anchor, side).next().is_some()
}

pub(in crate::popout) fn menu(
    mut menu: PopupMenu,
    weak: &WeakEntity<Popout>,
    h: AnyWindowHandle,
    anchor: Target,
    cx: &App,
) -> PopupMenu {
    let Ok(Ok((strip, labels))) = weak.read_with(cx, |p, cx| {
        p.desk
            .read_with(cx, |d, _| (Rc::new(Strip::capture(d, h)), Side::labels(d)))
    }) else {
        return menu;
    };
    for (side, label) in labels {
        let count = strip.targets(anchor, side).count();
        if count == 0 {
            continue;
        }
        let expected = strip.clone();
        let weak = weak.clone();
        menu = menu.item(PopupMenuItem::new(format!("{label} · {count}")).on_click(
            move |_, w, cx| {
                let _ = weak.update(cx, |p, cx| {
                    p.close_group(anchor, side, Some(&expected), w, cx)
                });
            },
        ));
    }
    menu
}

impl Popout {
    pub(in crate::popout) fn close_neighbors(
        &mut self,
        anchor: Target,
        side: Side,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_group(anchor, side, None, w, cx)
    }

    pub(crate) fn mcp_close_neighbors(
        &mut self,
        args: &serde_json::Value,
        views: &mut tab_search::Views,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        use tab_search::WindowTab;
        let (side, preview) = Side::request(args)?;
        let h = w.window_handle();
        let owner = self.desk.upgrade().ok_or("Workspace closed")?;
        let d = owner.read(cx);
        let anchor = match views.close_window_target(d, args, h)? {
            WindowTab::Editor(id) => Target::Editor(id),
            WindowTab::Blank(index) => Target::Blank(index),
            _ => return Err("Choose an editor window tab"),
        };
        let strip = Strip::capture(d, h);
        let count = strip.targets(anchor, side).count();
        if !preview && count > 0 {
            tab_search::Views::guard_tabs(d, cx)?;
            if d.window_tabs(h).iter().any(|t| t.e.read(cx).is_composing())
                || d.window_rows.get(&h.window_id()).is_some_and(|r| {
                    r.links
                        .values()
                        .any(|l| l.editor().is_some_and(|e| e.read(cx).is_composing()))
                })
            {
                return Err("Finish composing text first");
            }
            self.close_group(anchor, side, Some(&strip), w, cx);
            if Strip::capture(owner.read(cx), h).0.len() + count != strip.0.len() {
                return Err("Could not close the selected tabs. Refresh desktop_views");
            }
        }
        Ok(
            serde_json::json!({"preview":preview,"count":count,"closed":if preview{0}else{count},"stopped":null}),
        )
    }

    fn close_group(
        &mut self,
        anchor: Target,
        side: Side,
        expected: Option<&Strip>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blank.input.read(cx).is_composing()
            || self.blank.quick.is_some()
            || self.palette.is_some()
            || self.field_sheet.is_some()
            || self.link_choice.is_some()
            || self.picture.is_some()
        {
            return;
        }
        let h = w.window_handle();
        let desk = self.desk.clone();
        let result = self.owner.update(cx, |_, main, cx| {
            desk.update(cx, |d, cx| -> vault::Result<()> {
                if !d.has_window(h)
                    || d.move_progress.is_some()
                    || d.review.is_some()
                    || d.window_slides.contains_key(&h.window_id())
                {
                    return Err("Завершите текущую операцию перед закрытием вкладок".into());
                }
                let strip = Strip::capture(d, h);
                if expected.is_some_and(|old| *old != strip) {
                    return Err(
                        "Порядок или закрепление вкладок изменились. Откройте меню заново".into(),
                    );
                }
                let closing: Vec<_> = strip.targets(anchor, side).collect();
                if closing.is_empty() {
                    return Ok(());
                }
                let ids: HashSet<_> = closing
                    .iter()
                    .filter_map(|(_, target)| match target {
                        Target::Editor(id) => Some(*id),
                        _ => None,
                    })
                    .collect();
                let active = Target::current(d, h).ok_or("Нет активной вкладки")?;
                let switch = closing.iter().any(|&(_, target)| target == active);
                let keep = if switch { anchor } else { active };
                let mut entries = Vec::with_capacity(closing.len());
                if closing.iter().any(|(_, target)| match target {
                    Target::Editor(id) => d.window_base_edit(h, *id),
                    Target::Blank(i) => d.linked_base_edit(h, *i),
                }) {
                    d.guard_base_blocks(Some(h), cx);
                    return Err(d.status.clone());
                }
                if !ids.is_empty() && !d.settle_note_writes(cx) {
                    return Err(format!("Вкладки оставлены открытыми · {}", d.status));
                }
                // No change to ownership, tab order, or the reopen stack until every
                // affected editor has passed the shared save and revision checks.
                let positions: HashMap<_, _> = d
                    .tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.in_window(h) && ids.contains(&t.e.entity_id()))
                    .map(|(i, t)| (t.e.entity_id(), i))
                    .collect();
                for &(visual, target) in &closing {
                    let note = match target {
                        Target::Blank(_) => None,
                        Target::Editor(id) => {
                            let tab = &d.tabs[*positions.get(&id).ok_or("Вкладка перемещена")?];
                            if tab.conflict.is_some() {
                                return Err(format!("Разрешите конфликт · {}", tab.n.path));
                            }
                            let view = self.capture_note(d, tab, cx).ok_or_else(|| {
                                format!("Завершите ввод или загрузку · {}", tab.n.path)
                            })?;
                            Some((id, view))
                        }
                    };
                    let link = match target {
                        Target::Blank(i) => d.linked_tab(h, i),
                        _ => None,
                    };
                    let quick = match target {
                        Target::Blank(i) => d
                            .window_rows
                            .get(&h.window_id())
                            .and_then(|r| r.quick_tabs.get(&i))
                            .cloned(),
                        _ => None,
                    };
                    entries.push(Entry {
                        visual,
                        note,
                        link,
                        quick,
                    });
                }
                if !ids.is_empty() {
                    let skip: Vec<_> = d
                        .tabs
                        .iter()
                        .map(|t| t.e.entity_id())
                        .filter(|id| !ids.contains(id))
                        .collect();
                    if !d.sync_except(&skip, main, cx) {
                        return Err(format!("Вкладки оставлены открытыми · {}", d.status));
                    }
                    for (id, view) in entries.iter().filter_map(|entry| entry.note.as_ref()) {
                        if !positions
                            .get(id)
                            .and_then(|i| d.tabs.get(*i))
                            .is_some_and(|t| {
                                t.e.entity_id() == *id
                                    && t.in_window(h)
                                    && t.n.rev == view.revision
                                    && t.n.path == view.path
                                    && t.conflict.is_none()
                            })
                        {
                            return Err(format!(
                                "Заметка изменилась во время закрытия · {}",
                                view.path
                            ));
                        }
                    }
                }

                // Rebuild the mixed strip in visual order. A blank index is local
                // to the old strip and can change when a preceding blank closes.
                let mut slots = vault::EmptySlots::default();
                let mut blanks = Vec::new();
                let mut links = std::collections::BTreeMap::new();
                let mut quick_tabs = std::collections::BTreeMap::new();
                let mut notes = 0;
                let mut removed = closing.iter().peekable();
                for (pos, (target, _)) in strip.0.iter().copied().enumerate() {
                    if removed.peek().is_some_and(|(i, _)| *i == pos) {
                        removed.next();
                        continue;
                    }
                    match target {
                        Target::Editor(_) => notes += 1,
                        Target::Blank(i) => {
                            if let Some(link) = d.linked_tab(h, i) {
                                links.insert(blanks.len(), link);
                            }
                            if let Some(q) = d
                                .window_rows
                                .get(&h.window_id())
                                .and_then(|r| r.quick_tabs.get(&i))
                            {
                                quick_tabs.insert(blanks.len(), q.clone());
                            }
                            slots.insert(notes);
                            blanks.push(target == keep);
                        }
                    }
                }
                slots.retain_notes(notes);
                let row = d.window_rows.entry(h.window_id()).or_default();
                row.slots = slots;
                row.links = links;
                row.quick_tabs = quick_tabs;
                if blanks.is_empty() {
                    d.window_blanks.remove(&h.window_id());
                } else {
                    d.window_blanks.insert(h.window_id(), blanks);
                }
                let mut reload = false;
                for (i, t) in d
                    .tabs
                    .iter_mut()
                    .enumerate()
                    .filter(|(_, t)| t.in_window(h))
                {
                    let id = t.e.entity_id();
                    if ids.contains(&id) {
                        t.return_to_main(cx);
                        reload |= i == d.active;
                        self.readers.remove(&id);
                    } else if let Target::Editor(selected) = keep {
                        t.popout_selected = id == selected;
                    }
                }
                if reload {
                    d.reload_page(cx);
                    if d.graph.is_none() && d.picker.is_none() {
                        d.focus_document(main, cx);
                    }
                }
                if switch {
                    w.blur(cx);
                    self.blank.active = None;
                    self.resume_editor = true;
                    if let Target::Editor(_) = keep
                        && let Some(t) = d.window_tab(h)
                    {
                        d.visit_document(&t.n.path.clone());
                    }
                } else if matches!(keep, Target::Blank(_)) {
                    self.blank.active = d
                        .window_blanks
                        .get(&h.window_id())
                        .and_then(|b| b.iter().position(|v| *v));
                }
                for entry in entries.into_iter().rev() {
                    if let Some(link) = &entry.link {
                        link.park(&d.v, &d.tabs, &d.linked_sources, cx);
                    }
                    self.closed.push(entry);
                }
                d.prune_linked_sources();
                cx.notify();
                Ok(())
            })
        });
        self.format_error = match result {
            Ok(Ok(Ok(()))) => None,
            Ok(Ok(Err(e))) => Some(e),
            _ => Some("Главное окно недоступно".into()),
        };
        cx.notify();
    }
}
