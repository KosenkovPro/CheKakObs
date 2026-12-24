use super::*;
use gpui_component::input::{Rope, RopeExt};
use ropey::{LineType, extra::esoterica::ropes_are_instances};
use std::sync::Weak;
use vault::suggest::{Cache, Query, Suggestions};

const PAGE: usize = 6;
#[derive(Default)]
pub(super) struct Wiki {
    pub dirty: Option<EntityId>,
    cache: Cache,
    pub pair: Option<vault::block_links::Pair>,
    pub popup: Option<Popup>,
}
pub(super) struct Popup {
    editor: EntityId,
    source: Rope,
    vault: Weak<Vault>,
    generation: Arc<()>,
    stamp: Arc<()>,
    task: Option<Task<()>>,
    at: usize,
    query: Query,
    anchor: Point<Pixels>,
    pub list: Suggestions,
    pub selected: usize,
    pub pending: bool,
}
impl Popup {
    fn current(&self, s: &Desk, w: &Window, cx: &App) -> bool {
        if !self.vault.ptr_eq(&Arc::downgrade(&s.v))
            || s.preview()
            || s.graph.is_some()
            || s.special_view()
            || s.picker.is_some()
            || s.rename.is_some()
            || s.manager.is_some()
            || s.slides.is_some()
            || s.pairing.is_some()
            || s.clip.is_some()
            || s.proposal.is_some()
            || s.publish.is_some()
        {
            return false;
        }
        let Some(t) = s.tabs.get(s.active) else {
            return false;
        };
        let e = t.e.read(cx);
        t.e.entity_id() == self.editor
            && t.conflict.is_none()
            && !e.is_composing()
            && e.focus_handle(cx).is_focused(w)
            && e.selections().len() == 1
            && e.selected_range() == (self.at..self.at)
            && ropes_are_instances(e.text(), &self.source)
    }
    pub(super) fn token(&self) -> Arc<()> {
        self.stamp.clone()
    }
}
impl Desk {
    pub(super) fn sync_wiki(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.wiki.popup
            && !p.current(self, w, cx)
        {
            self.wiki.popup = None
        }
        let Some(editor) = self.wiki.dirty.take() else {
            return;
        };
        let Some(t) = self
            .tabs
            .get(self.active)
            .filter(|t| t.e.entity_id() == editor)
        else {
            return;
        };
        let e = t.e.read(cx);
        let r = e.selected_range();
        if !r.is_empty() || e.is_composing() || !e.focus_handle(cx).is_focused(w) {
            return;
        }
        let at = r.start;
        let rope = e.text();
        let start = rope.line_to_byte_idx(rope.byte_to_line_idx(at, LineType::LF), LineType::LF);
        if at - start < 2 {
            return;
        }
        let near = rope.ceil_char_boundary(at.saturating_sub(1026)).max(start);
        if !rope.slice(near..at).to_string().contains("[[") {
            return;
        }
        let draft = e.value().to_string();
        let Some(query) = Query::parse(&draft, at) else {
            return;
        };
        let anchor = e.range_to_bounds(&r).map_or_else(
            || {
                point(
                    w.viewport_size().width * 0.4,
                    w.viewport_size().height * 0.4,
                )
            },
            |b| b.bottom_left(),
        );
        let mut popup = Popup {
            editor,
            at,
            source: rope.clone(),
            vault: Arc::downgrade(&self.v),
            generation: Arc::new(()),
            stamp: Arc::new(()),
            task: None,
            query: query.clone(),
            anchor,
            list: Default::default(),
            selected: 0,
            pending: true,
        };
        if !popup.current(self, w, cx) {
            return;
        }
        let token = Arc::downgrade(&popup.generation);
        let vault = self.v.clone();
        let from = t.n.path.clone();
        let rules = self.workspace.search.excluded.clone();
        let cache = self.wiki.cache.clone();
        let draft = Arc::new(draft);
        popup.task = Some(cx.spawn(async move |this, cx| {
            for (q, pending) in query
                .first_pass()
                .into_iter()
                .map(|q| (q, true))
                .chain(std::iter::once((query, false)))
            {
                let (v, from, draft, cache, flag, rules) = (
                    vault.clone(),
                    from.clone(),
                    draft.clone(),
                    cache.clone(),
                    token.clone(),
                    rules.clone(),
                );
                let list = cx
                    .background_executor()
                    .spawn(async move {
                        let rules = vault::Exclusions::parse(&rules).unwrap_or_default();
                        cache.complete(&v, &from, &draft, &q, &rules, || flag.strong_count() == 0)
                    })
                    .await;
                if this
                    .update(cx, |s, cx| {
                        let Some(p) = s.wiki.popup.as_mut() else {
                            return false;
                        };
                        if !token.ptr_eq(&Arc::downgrade(&p.generation)) {
                            return false;
                        }
                        let chosen = p.list.choices.get(p.selected).filter(|_| p.selected != 0);
                        p.selected = chosen
                            .and_then(|c| list.choices.iter().position(|row| row.link == c.link))
                            .unwrap_or(0);
                        p.list = list;
                        p.stamp = Arc::new(());
                        p.pending = pending;
                        cx.notify();
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    return;
                }
            }
        }));
        self.wiki.popup = Some(popup);
    }
    pub(super) fn accept_wiki(
        &mut self,
        id: usize,
        stamp: &Arc<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &self.wiki.popup else { return };
        if !Arc::ptr_eq(&p.stamp, stamp) || !p.current(self, w, cx) {
            return;
        }
        let Some(choice) = p.list.choices.get(id) else {
            return;
        };
        let query = p.query.clone();
        let choice = choice.clone();
        self.wiki.popup = None;
        let result = (|| -> Result<(), String> {
            let t = &self.tabs[self.active];
            let editor = t.e.clone();
            let draft = editor.read(cx).value();
            if choice.needs_id() && choice.path != t.n.path {
                self.check_target(&choice.path, cx)?;
                if self.v.changed(&t.n.path, &t.n.rev) || !choice.valid(&self.v, &t.n.path, &draft)
                {
                    return Err("Файл изменился · обновите подсказки".into());
                }
                if t.n.text != draft.as_ref() && !self.sync(w, cx) {
                    return Err(self.status.clone());
                }
            }
            let t = &self.tabs[self.active];
            let state = editor.read(cx);
            if t.e != editor || state.value() != draft {
                return Err("Редактор изменился".into());
            }
            let mut edit = choice.edit(&self.v, &t.n, &draft, &query, self.workspace.links)?;
            let start = state.text().offset_to_offset_utf16(edit.range.start);
            let end = state.text().offset_to_offset_utf16(edit.range.end);
            let updates = edit.pair.as_mut().map(|p| p.toggle(&self.v)).transpose()?;
            editor.update(cx, |e, cx| {
                e.focus(w, cx);
                e.replace_text_in_range(Some(start..end), &edit.text, w, cx);
                e.set_selected_range(edit.cursor..edit.cursor, cx)
            });
            if let Some(notes) = updates {
                self.wiki.pair = edit.pair;
                self.install_pair(notes, w, cx)
            }
            self.preview_draft(&editor, cx);
            self.checkpoint(cx);
            Ok(())
        })();
        if let Err(e) = result {
            self.status = e
        }
        cx.notify()
    }
    fn check_target(&self, path: &str, cx: &App) -> Result<(), String> {
        for t in self.tabs.iter().filter(|t| t.n.path == path) {
            let e = t.e.read(cx);
            if t.conflict.is_some()
                || t.popout.is_some()
                || e.is_composing()
                || e.value().as_ref() != t.n.text.as_str()
                || self.v.changed(path, &t.n.rev)
            {
                return Err(format!("Проверьте изменения в {path}"));
            }
        }
        Ok(())
    }
    fn install_pair(
        &mut self,
        (source, target): (vault::Note, vault::Note),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for t in &mut self.tabs {
            if t.n.path == target.path {
                t.e.update(cx, |e, cx| {
                    reload::replace(e, &t.n.text, &target.text, w, cx)
                });
                t.n = target.clone()
            } else if t.n.path == source.path {
                t.n = source.clone()
            }
        }
        if let Some(tags) = &mut self.tags {
            tags.update_note(&source);
            tags.update_note(&target)
        }
        self.reload_page(cx);
        self.build_graph(true, cx);
        if !self.term.is_empty() {
            self.refresh(cx)
        }
        self.status = format!("{} · {}", source.path, target.path)
    }
    pub(super) fn wiki_history(&mut self, undo: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(pair) = &self.wiki.pair else { return };
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        let e = t.e.read(cx);
        if self.preview()
            || pair.applied() != undo
            || e.is_composing()
            || !e.focus_handle(cx).is_focused(w)
            || !pair.matches_source(&self.v, &t.n, &e.value(), undo)
        {
            return;
        }
        let weak = cx.weak_entity();
        w.defer(cx, move |w, cx| {
            let _ = weak.update(cx, |s, cx| {
                let Some(pair) = &s.wiki.pair else { return };
                let Some(t) = s.tabs.get(s.active) else {
                    return;
                };
                if pair.applied() != undo
                    || !pair.matches_source(&s.v, &t.n, &t.e.read(cx).value(), !undo)
                {
                    return;
                }
                let result = s
                    .check_target(pair.target(), cx)
                    .and_then(|_| s.wiki.pair.as_mut().unwrap().toggle(&s.v));
                match result {
                    Ok(notes) => {
                        s.install_pair(notes, w, cx);
                        s.checkpoint(cx);
                    }
                    Err(e) => s.status = format!("ID блока не изменён · {e}"),
                }
                cx.notify()
            });
        });
    }
    pub(super) fn wiki_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = &self.wiki.popup else {
            return false;
        };
        if !p.current(self, w, cx) {
            self.wiki.popup = None;
            return false;
        }
        let key = &event.keystroke;
        if key.modifiers.control
            || key.modifiers.platform
            || key.modifiers.alt
            || key.modifiers.shift
        {
            return false;
        }
        self.wiki_action(key.key.as_str(), w, cx)
    }
    pub(super) fn wiki_action(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = &self.wiki.popup else {
            return false;
        };
        if !p.current(self, w, cx) {
            return false;
        }
        let len = p.list.choices.len();
        let selected = p.selected;
        match key {
            "escape" => self.wiki.popup = None,
            "up" | "down" if len > 0 => {
                let delta = if key == "down" { 1 } else { len - 1 };
                self.wiki.popup.as_mut().unwrap().selected = (selected + delta) % len;
            }
            "enter" | "tab" if len > 0 => {
                let stamp = p.token();
                self.accept_wiki(selected, &stamp, w, cx)
            }
            _ => return false,
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
        true
    }
    pub(super) fn wiki_view(&self, p: &Popup, w: &Window, cx: &Context<Self>) -> impl IntoElement {
        let hover = self.selected();
        let mut list = div()
            .id("wikilinks")
            .occlude()
            .flex()
            .flex_col()
            .p_1()
            .gap_1()
            .w(px(360.))
            .bg(self.panel())
            .border_1()
            .border_color(hover)
            .rounded_lg()
            .shadow_lg()
            .text_sm();
        let start = p.selected / PAGE * PAGE;
        for (i, c) in p.list.choices.iter().enumerate().skip(start).take(PAGE) {
            let token = p.token();
            let detail = if c.needs_id() {
                format!(
                    "Добавить ID · {}{}",
                    c.path,
                    if c.excluded {
                        " · исключено"
                    } else {
                        ""
                    }
                )
            } else if c.excluded {
                format!("{} · исключено", c.path)
            } else {
                c.path.clone()
            };
            list = list.child(
                div()
                    .id(("wiki", i))
                    .px_2()
                    .py_1()
                    .flex()
                    .flex_col()
                    .rounded_md()
                    .cursor_pointer()
                    .when(i == p.selected, |d| d.bg(hover))
                    .hover(move |d| d.bg(hover))
                    .child(div().truncate().child(c.label.clone()))
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(self.accent())
                            .child(detail),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, w, cx| {
                            cx.stop_propagation();
                            w.prevent_default();
                            s.accept_wiki(i, &token, w, cx)
                        }),
                    ),
            );
        }
        let help = if p.list.choices.is_empty() {
            if p.pending {
                "Поиск ссылок…"
            } else {
                "Совпадений нет · Esc"
            }
            .into()
        } else {
            format!(
                "{} / {}{}   ↑ ↓   Enter  Вставить   Esc  Закрыть",
                p.selected + 1,
                p.list.choices.len(),
                if p.list.more {
                    "+"
                } else if p.pending {
                    "…"
                } else {
                    ""
                }
            )
        };
        list = list.child(
            div()
                .text_xs()
                .px_2()
                .py_1()
                .text_color(self.accent())
                .child(help),
        );
        let anchor = self
            .tabs
            .get(self.active)
            .and_then(|t| t.e.read(cx).range_to_bounds(&(p.at..p.at)))
            .map_or(p.anchor, |b| b.bottom_left());
        let height = px(38. + p.list.choices.len().min(PAGE) as f32 * 49.);
        let y = if anchor.y + height > w.viewport_size().height && anchor.y > height {
            anchor.y - height - px(24.)
        } else {
            anchor.y + px(4.)
        };
        anchored()
            .position(point(anchor.x, y))
            .snap_to_window_with_margin(px(6.))
            .child(list)
    }
}
