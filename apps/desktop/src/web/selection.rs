use super::*;
use std::{ops::Range, time::Instant};

#[derive(Default)]
pub(super) struct Selection {
    anchor: Option<usize>,
    head: usize,
    dragging: bool,
    click: Option<usize>,
    motion: Option<Instant>,
}

#[derive(Clone, Copy)]
enum Action {
    All,
    Copy,
    Clear,
    Start,
    End,
}

enum Pointer {
    Down(usize, bool),
    Move,
    Up,
    Cancel,
}

impl Page {
    pub(super) fn selected(&self) -> Option<Range<usize>> {
        let s = &self.selection;
        let a = s.anchor?;
        let range = a.min(s.head)..a.max(s.head);
        self.text.as_ref()?.get(range.clone())?;
        (!range.is_empty()).then_some(range)
    }

    pub(super) fn copy_source(&self) -> Option<&str> {
        let text = self.text.as_deref()?;
        match self.selected() {
            Some(r) => text.get(r),
            None => Some(text),
        }
    }

    pub(super) fn select(&mut self, anchor: usize, head: usize) -> Result<(), &'static str> {
        let text = self.text.as_deref().ok_or("Open the reader first")?;
        if !text.is_char_boundary(anchor) || !text.is_char_boundary(head) || anchor == head {
            return Err("Use two distinct UTF-8 byte boundaries in reader text");
        }
        self.nav.focus = None;
        self.selection = Selection {
            anchor: Some(anchor),
            head,
            ..Default::default()
        };
        Ok(())
    }

    pub(super) fn copy_selection(&self, cx: &mut App) -> Result<(), &'static str> {
        let range = self.selected().ok_or("Select reader text first")?;
        let selected = self
            .text
            .as_deref()
            .and_then(|s| s.get(range))
            .ok_or("Selection changed")?;
        cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
        Ok(())
    }

    pub(super) fn selection_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Desk>) -> bool {
        let Some(text) = &self.text else { return false };
        match hotkeys::chord(&e.keystroke).as_deref() {
            Some("Ctrl+A") => {
                if !e.is_held {
                    let _ = self.select(0, text.len());
                }
            }
            Some("Ctrl+C") if self.selected().is_some() => {
                if !e.is_held {
                    let _ = self.copy_selection(cx);
                }
            }
            _ if e.keystroke.key == "escape"
                && (self.selected().is_some() || self.selection.dragging) =>
            {
                self.selection = Selection::default();
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn pointer(
        &mut self,
        event: Pointer,
        pos: Point<Pixels>,
        layout: &TextLayout,
        cx: &mut Context<Desk>,
    ) {
        let Some(text) = self.text.as_deref() else {
            return;
        };
        let s = &mut self.selection;
        if !matches!(event, Pointer::Down(..)) && !s.dragging {
            return;
        }
        if matches!(event, Pointer::Cancel) {
            s.dragging = false;
            s.motion = None;
            s.click = None;
            return;
        }
        let hit = layout.index_for_position(pos);
        let at = hit.unwrap_or_else(|i| i).min(text.len());
        if !text.is_char_boundary(at) {
            return;
        }
        match event {
            Pointer::Down(count, shift) => {
                self.nav.focus = None;
                if count >= 2 && !shift {
                    let span = if count == 2 {
                        vault::word_at(text, at).unwrap_or(at..at)
                    } else {
                        let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
                        let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
                        start..end
                    };
                    *s = Selection {
                        anchor: Some(span.start),
                        head: span.end,
                        ..Default::default()
                    };
                } else {
                    if !shift || s.anchor.is_none() {
                        s.anchor = Some(at);
                    }
                    s.head = at;
                    s.dragging = true;
                    s.motion = None;
                    s.click = if shift { None } else { hit.ok() };
                }
            }
            Pointer::Move | Pointer::Up => {
                if at != s.head {
                    s.click = None;
                }
                if matches!(event, Pointer::Move) && s.anchor != Some(at) {
                    s.motion.get_or_insert_with(Instant::now);
                }
                s.head = at;
                if matches!(event, Pointer::Up) {
                    s.dragging = false;
                    s.motion = None;
                    if s.click.take() == Some(at) && hit.is_ok() {
                        let links = &self.nav.links;
                        let i = links.partition_point(|l| l.range.end <= at);
                        if links.get(i).is_some_and(|l| l.range.contains(&at)) {
                            let _ = self.follow(i, cx);
                        }
                    }
                }
            }
            Pointer::Cancel => return,
        }
        cx.notify();
    }

    pub(super) fn selection_menu(
        &self,
        body: Div,
        desk: WeakEntity<Desk>,
        focus: FocusHandle,
    ) -> AnyElement {
        let key = Rc::downgrade(&self.life);
        let generation = self.generation;
        let selection = self.selected();
        body.id(("reader-selection", self.player_id))
            .context_menu(move |mut menu, _, cx| {
                let Ok(lang) = desk.read_with(cx, |d, _| d.appearance.language) else {
                    return menu;
                };
                let active = selection.is_some();
                for (action, title, show) in [
                    (
                        Action::Copy,
                        lang.text("Копировать выделение", "Copy selection"),
                        active,
                    ),
                    (Action::All, lang.text("Выделить всё", "Select all"), true),
                    (
                        Action::Start,
                        lang.text("К началу выделения", "Show selection start"),
                        active,
                    ),
                    (
                        Action::End,
                        lang.text("К концу выделения", "Show selection end"),
                        active,
                    ),
                    (
                        Action::Clear,
                        lang.text("Снять выделение", "Clear selection"),
                        active,
                    ),
                ] {
                    if !show {
                        continue;
                    }
                    let desk = desk.clone();
                    let key = key.clone();
                    let selection = selection.clone();
                    let focus = focus.clone();
                    menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                        let _ = desk.update(cx, |d, cx| {
                            let Some(i) = d.web.locate(&key) else { return };
                            if !d.workspace.web || d.web_obscured() || d.mcp_dialog_open() {
                                return;
                            }
                            let p = &mut d.web.items[i];
                            if !p.presented.get()
                                || generation != p.generation
                                || p.selected() != selection
                            {
                                return;
                            }
                            let Some(text) = p.text.as_ref() else { return };
                            match action {
                                Action::Copy => {
                                    let _ = p.copy_selection(cx);
                                }
                                Action::All => {
                                    let _ = p.select(0, text.len());
                                }
                                Action::Clear => p.selection = Selection::default(),
                                Action::Start | Action::End => {
                                    let _ = p.reveal_selection(matches!(action, Action::End));
                                }
                            }
                            focus.focus(w, cx);
                            cx.notify();
                        });
                    }));
                }
                menu
            })
            .into_any_element()
    }

    pub(super) fn selectable_body(
        &self,
        div: Div,
        layout: TextLayout,
        desk: WeakEntity<Desk>,
        focus: FocusHandle,
    ) -> Div {
        let key = Rc::downgrade(&self.life);
        let generation = self.generation;
        let dragging = self.selection.dragging;
        let div = if dragging && self.selection.motion.is_some() {
            let key = key.clone();
            let desk = desk.clone();
            let layout = layout.clone();
            let focus = focus.clone();
            div.child(
                canvas(
                    |_, _, _| (),
                    move |_, _, w, _| {
                        w.on_next_frame(move |w, cx| {
                            let _ = desk.update(cx, |d, cx| {
                                let Some(i) = d.web.locate(&key) else { return };
                                let stop = !w.is_window_active()
                                    || !focus.is_focused(w)
                                    || d.web_obscured()
                                    || d.mcp_dialog_open();
                                let p = &mut d.web.items[i];
                                if p.generation != generation || !p.selection.dragging {
                                    return;
                                }
                                let Some(last) = p.selection.motion else {
                                    return;
                                };
                                let pos = w.mouse_position();
                                if stop || !p.presented.get() {
                                    p.pointer(Pointer::Cancel, pos, &layout, cx);
                                    return;
                                }
                                let bounds = p.nav.scroll.bounds();
                                let speed = crate::drag_scroll::edge_speed(
                                    (pos.y - bounds.top()).into(),
                                    bounds.size.height.into(),
                                );
                                if speed == 0. || !bounds.contains(&pos) {
                                    return;
                                }
                                let now = Instant::now();
                                let delta =
                                    speed * now.duration_since(last).as_secs_f32().min(0.05);
                                let offset = p.nav.scroll.offset();
                                let y = (offset.y + px(delta))
                                    .clamp(-p.nav.scroll.max_offset().y, px(0.));
                                // Refresh the endpoint even on the last frame at the scroll limit.
                                let hit = layout.index_for_position(pos).unwrap_or_else(|i| i);
                                if y != offset.y || hit != p.selection.head {
                                    p.selection.motion = Some(now);
                                    p.pointer(Pointer::Move, pos, &layout, cx);
                                    p.nav.scroll.set_offset(point(offset.x, y));
                                }
                            });
                        });
                    },
                )
                .absolute(),
            )
        } else {
            div
        };
        let handle = move |event, pos, cx: &mut App| {
            let _ = desk.update(cx, |d, cx| {
                let Some(i) = d.web.locate(&key) else { return };
                if !d.workspace.web || d.web_obscured() || d.mcp_dialog_open() {
                    return;
                }
                let page = &mut d.web.items[i];
                if page.generation == generation && page.presented.get() {
                    page.pointer(event, pos, &layout, cx);
                }
            });
        };
        let down = handle.clone();
        let movement = handle.clone();
        let up = handle.clone();
        div.cursor_text()
            .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                focus.focus(w, cx);
                down(
                    Pointer::Down(e.click_count as usize, e.modifiers.shift),
                    e.position,
                    cx,
                );
            })
            .on_mouse_move(move |e, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    movement(Pointer::Move, e.position, cx);
                } else if dragging {
                    movement(Pointer::Cancel, e.position, cx);
                }
            })
            .on_mouse_up(MouseButton::Left, move |e, _, cx| {
                up(Pointer::Up, e.position, cx)
            })
            .on_mouse_up_out(MouseButton::Left, move |e, _, cx| {
                handle(Pointer::Cancel, e.position, cx)
            })
    }
}
