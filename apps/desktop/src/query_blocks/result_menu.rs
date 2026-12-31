use super::*;
use search_panel::ResultAction;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct MatchKey {
    pub(super) host: Host,
    pub(super) row: usize,
    pub(super) revision: u64,
}

impl MatchKey {
    fn valid(self, d: &Desk, path: &str, hit: Option<&vault::SearchHit>, cx: &App) -> Option<()> {
        let blocks = match self.host {
            Host::Pane(PaneTarget::Active) => &d.embeds.blocks,
            Host::Pane(pane) => &pane.pane(d)?.embeds.blocks,
            Host::Window(id) => &d.window_blocks.get(&id).filter(|win| win.active)?.queries,
        };
        if let Some((stamp, mask)) = &blocks.live {
            let (queries, visible) = d.current_queries(self.host, cx).ok()?;
            if !d.live_in_host(self.host)
                || visible == 0
                || visible != *mask
                || !stamp.ptr_eq(&Arc::downgrade(&queries))
            {
                return None;
            }
        }
        let id = *blocks.rows.get(&self.row)?.as_ref().ok()?;
        let slot = blocks.slots.get(id)?;
        if !d.workspace.search_enabled
            || slot.revision != self.revision
            || slot.loading_group().is_some()
            || !blocks.source.ptr_eq(&Arc::downgrade(&d.v))
            || blocks.excluded != d.workspace.search.excluded
        {
            return None;
        }
        let group = slot
            .result
            .as_ref()?
            .groups
            .iter()
            .find(|g| g.path == path)?;
        if hit.is_some_and(|h| blocks.collapsed(self.row, path) || !group.lines.contains(h)) {
            return None;
        }
        Some(())
    }

    pub(crate) fn current(self, d: &Desk, path: &str, hit: &vault::SearchHit, cx: &App) -> bool {
        self.valid(d, path, Some(hit), cx).is_some()
    }

    pub(crate) fn origin(self, version: Weak<()>, w: &Window) -> preview::SearchSource {
        let window = matches!(self.host, Host::Window(_)).then(|| w.window_handle());
        preview::SearchSource::Results(version, window)
    }
}

impl Desk {
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn query_row_menu(
        &self,
        button: Stateful<Div>,
        host: Host,
        row: usize,
        slot: &Slot,
        path: &str,
        hit: Option<&vault::SearchHit>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let key = MatchKey {
            host,
            row,
            revision: slot.revision,
        };
        let version = Arc::downgrade(&slot.version);
        let saved = hit.cloned();
        let path = path.to_owned();
        let desk = cx.weak_entity();
        search_panel::result_menu(
            button,
            self.appearance.language,
            self.result_source(&path),
            path.clone(),
            hit,
            move |action, w, cx| {
                let _ = desk.update(cx, |d, cx| {
                    let hit = saved.as_ref();
                    if version.strong_count() == 0
                        || d.mcp_dialog_open()
                        || d.jump_busy(cx)
                        || key.valid(d, &path, hit, cx).is_none()
                    {
                        return;
                    }
                    match action {
                        ResultAction::Checked(part) => {
                            if let Some(hit) = hit {
                                let _ = d.copy_search_match(
                                    path.clone(),
                                    hit.clone(),
                                    key.origin(version.clone(), w),
                                    key,
                                    part,
                                    cx,
                                );
                            }
                        }
                        ResultAction::Copy(_) => {
                            d.search_panel.match_copy = None;
                            action.dispatch(&d.v, &path, hit, cx);
                        }
                        ResultAction::Open(open) => d.query_target(
                            host,
                            path.clone(),
                            hit.map(|h| h.row),
                            open,
                            hit,
                            version.clone(),
                            w,
                            cx,
                        ),
                    }
                });
            },
        )
    }
}
