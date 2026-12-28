use super::*;
use crate::search_panel::mcp::{Step, Surface};
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
impl Popout {
    pub(in crate::popout) fn mcp_window_search(
        &mut self,
        target: Target,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        let h = w.window_handle();
        let s = &self.search;
        if s.input.read(cx).is_composing()
            || self.blank.input.read(cx).is_composing()
            || self.palette.is_some()
            || self.picture.is_some()
            || self.field_sheet.is_some()
            || self.link_choice.is_some()
            || self.blank.quick.is_some()
        {
            return Err("Finish window input first");
        }
        let text = s.input.read(cx).value();
        let step = self
            .desk
            .read_with(cx, |d, cx| {
                if Target::current(d, h) != Some(target)
                    || d.window_slides.contains_key(&h.window_id())
                {
                    return Err("Window changed");
                }
                let waiting = s.pending
                    || s.waiting
                    || text.trim() != s.last_query
                    || (!s.last_query.is_empty()
                        && (s.scope.as_ref().is_none_or(|scope| !scope.current(d))
                            || s.groups.collapsed != d.workspace.search.collapsed));
                Surface {
                    identity: s.input.entity_id(),
                    editor: match target {
                        Target::Editor(id) if !self.readers.contains_key(&id) =>
                            d.window_tab(h).filter(|t|!t.opening).map(|t|t.e.clone()),
                        Target::Blank(i) => d.linked_tab(h,i).and_then(|link|link.editor()),
                        _ => None,
                    },
                    menu: s.menu,
                    menu_cursor: &s.menu_cursor,
                    suggestions: &s.suggestions,
                    query: text.as_ref(),
                    selection: s.input.read(cx).selected_range(),
                    visible: s.visible,
                    generation: s.generation,
                    case: s.case,
                    start: s.page,
                    page_size: PAGE,
                    waiting,
                    turning: s.turning_group(),
                    selected: (s.len() > 0).then_some(s.selected),
                    closed: &|path| s.groups.closed(path),
                    rows: s.results.as_ref(),
                }
                .dispatch(d, name, a, cx)
            })
            .map_err(|_| "Workspace closed")??;
        match step {
            Step::Reply(v) => return Ok(v),
            Step::Query(term, case) => self.saved_search(term, case, w, cx),
            Step::Page(start) => self.start_search(start, start != self.search.page, cx),
            Step::Suggest(choice) => {
                if let Some((index,item)) = choice {
                    self.search.suggestions.select(index,item);
                } else {
                    self.search.suggestions = Default::default();
                }
            }
            Step::RunSuggestion(item) => self.pick_search_suggestion(search_panel::Pick::Run(item),w,cx),
            Step::SelectText(range) => {
                search_panel::select_text(&self.search.input,range,w,cx)?;
                self.search.enter = None;
            }
            Step::InsertOperator(op) => {
                op.insert(&self.search.input,w,cx)?;
                self.search.menu = None;
                self.start_search(0,true,cx);
            }
            Step::Menu(menu) => {
                self.search.menu = menu;
                self.search.menu_cursor = Default::default();
                if menu.is_some() {
                    self.search.enter = None;
                    self.search.input.update(cx, |q, cx| q.focus(w, cx));
                }
            }
            Step::MenuSelect(index, action) => self.search.menu_cursor.select(index, action),
            Step::Setting(action) => {
                self.search.menu = None;
                cx.notify();
                let fold = if let search_panel::Action::FoldAll(v) = &action {
                    Some(*v)
                } else {
                    None
                };
                let reply = self
                    .desk
                    .update(cx, |d, cx| d.apply_search_setting(action, cx))
                    .map_err(|_| "Workspace closed")??;
                if reply["state"] == "saved"
                    && let Some(v) = fold
                {
                    self.search.groups.collapsed = v;
                    self.search.groups.exceptions.clear();
                    self.search.regroup();
                    cx.notify()
                }
                return Ok(reply);
            }
            Step::Bookmark => {
                self.search.menu = None;
                self.bookmark_query(cx);
                cx.notify();
            }
            Step::Copy(text) => {
                self.search.menu = None;
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                cx.notify();
                return Ok(json!({"state":"copied"}));
            }
            Step::Fold(path) => {
                let s = &mut self.search;
                if !s.groups.exceptions.remove(&path) {
                    s.groups.exceptions.insert(path);
                }
                s.regroup();
            }
            Step::Turn(i, _, fwd) => self.turn_excerpts(i, fwd, cx),
            Step::Select(i) => {
                let s = &mut self.search;
                s.enter = None;
                s.jump = Arc::new(());
                s.select(i);
                s.groups.reveal(i)
            }
            Step::Preview(path, row) => {
                let origin =
                    crate::preview::SearchSource::Results(self.search.groups.version(), Some(h));
                return self
                    .desk
                    .update(cx, |d, cx| d.agent_search_preview(path, row, origin, w, cx))
                    .map_err(|_| "Workspace closed")?;
            }
            Step::Open(i, path, hit, dup) => {
                let (current, loaded) = self.search.item(i).ok_or("Search changed")?;
                if path != current || hit.is_some() && hit != loaded {
                    return Err("Search changed");
                }
                self.open_search_item(i, dup, hit.is_none(), w, cx)
            }
            Step::Show => self.open_search(w, cx),
            Step::Hide => self.hide_search(w, cx),
        }
        cx.notify();
        Ok(json!({"state":"dispatched"}))
    }
}
