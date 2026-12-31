use super::*;
use crate::search_navigation::WindowHit;

impl Desk {
    // All activation paths use the same panel identity. A detached rail owns
    // its local tabs, while a linked report routes to the main editor.
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn route_backlink(
        &mut self,
        owner: Option<EntityId>,
        host: Option<AnyWindowHandle>,
        stamp: Arc<()>,
        path: String,
        hit: Option<vault::SearchHit>,
        opening: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opening = if self.v.contains_note(&path) || matches!(opening, SearchOpen::Place(_)) {
            opening
        } else {
            SearchOpen::Current
        };
        if let (Some(host), Some(id)) = (host, owner)
            && self.rail_by_id(id).is_some()
        {
            self.open_rail_hit(host, id, stamp, path, hit, opening, w, cx);
            return;
        }
        let group = Arc::downgrade(&self.main_links[0].group);
        let run = move |d: &mut Desk, w: &mut Window, cx: &mut Context<Desk>| {
            if d.jump_busy(cx)
                || d.mcp_dialog_open()
                || !d.backlink_current(owner, &stamp, cx)
                || !group.ptr_eq(&Arc::downgrade(&d.main_links[0].group))
            {
                return;
            }
            if host.is_some() {
                w.activate_window();
            }
            if d.place_file_result(
                &path,
                hit.as_ref(),
                opening,
                crate::search_navigation::ResultOrigin::Backlink(owner, stamp.clone()),
                w,
                cx,
            ) {
                return;
            }
            match (opening, hit) {
                (SearchOpen::Place(place), Some(hit)) => {
                    let task = WindowHit::start(d, path.clone(), hit, cx);
                    d.defer_hit(task, w, cx, move |checked, d, w, cx| {
                        if !group.ptr_eq(&Arc::downgrade(&d.main_links[0].group))
                            || !d.backlink_current(owner, &stamp, cx)
                            || d.mcp_dialog_open()
                        {
                            return;
                        }
                        if let Err(message) =
                            d.place_search_result(&path, place, Some(checked), w, cx)
                        {
                            d.status = message;
                        }
                        cx.notify();
                    });
                }
                (SearchOpen::Place(place), None) => {
                    if let Err(message) = d.place_search_result(&path, place, None, w, cx) {
                        d.status = message;
                    }
                }
                (SearchOpen::Duplicate, Some(hit)) => d.duplicate_search_hit(path, hit, w, cx),
                (SearchOpen::Duplicate, None) => {
                    if let Err(message) = d.new_note_tab(path, w, cx) {
                        d.status = message;
                    }
                }
                (SearchOpen::Current, Some(hit)) => d.open_checked_hit(path, hit, true, w, cx),
                (SearchOpen::Current, None) => d.action(Cmd::Open(path), w, cx),
            }
            cx.notify();
        };
        if let Some(host) = host {
            self.linked_route(host, cx, run);
        } else {
            run(self, w, cx);
        }
    }

    pub(crate) fn backlink_current(
        &mut self,
        owner: Option<EntityId>,
        stamp: &Arc<()>,
        cx: &App,
    ) -> bool {
        if !self.workspace.backlinks {
            return false;
        }
        let Some(p) = self.mentions_mut(owner) else {
            return false;
        };
        let input = p.filter.read(cx);
        if !Arc::ptr_eq(stamp, &p.stamp)
            || input.is_composing()
            || if p.show_filter {
                p.query != input.value().as_ref()
            } else {
                !p.query.is_empty()
            }
        {
            return false;
        }
        let (target, revision, source) = (p.target.clone(), p.target_rev.clone(), p.source.clone());
        source.ptr_eq(&Arc::downgrade(&self.v))
            && self
                .mention_tab(owner)
                .is_some_and(|t| !t.opening && t.n.path == target && t.n.rev == revision)
    }
}
