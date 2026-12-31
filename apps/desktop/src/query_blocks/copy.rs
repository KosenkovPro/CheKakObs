use super::*;

pub(super) struct CopyMenu {
    pub row: usize,
    job: Arc<()>,
    pub results: Option<Results>,
    changed: bool,
    loading: Weak<()>,
}
impl CopyMenu {
    pub fn changed(&self) -> bool {
        self.changed || (self.results.is_none() && self.loading.strong_count() == 0)
    }
}
impl Desk {
    pub(super) fn query_copy(
        &mut self,
        host: Host,
        row: usize,
        id: usize,
        format: Option<vault::SearchCopy>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let vault = self.v.clone();
        let engine = self.search_index.clone();
        if !self.workspace.search_enabled {
            return Err("Search disabled");
        }
        let rules = self.workspace.search.excluded.clone();
        let blocks = self.host_queries(host).ok_or("Query closed")?;
        if blocks.excluded != rules || !blocks.source.ptr_eq(&Arc::downgrade(&vault)) {
            return Err("Wait for search settings to refresh");
        }
        if blocks.rows.get(&row) != Some(&Ok(id)) {
            return Err("Query moved");
        }
        if blocks.copy.as_ref().is_some_and(|m| m.row == row) {
            if let Some(format) = format {
                let output = blocks
                    .copy
                    .as_ref()
                    .and_then(|m| m.results.as_ref())
                    .ok_or("Wait for the complete list or refresh the query")?
                    .copy_in(&vault, format)
                    .ok_or_else(|| format.copy_error(vault::UiLanguage::En))?;
                cx.write_to_clipboard(ClipboardItem::new_string(output));
            }
            blocks.copy = None;
            cx.notify();
            return Ok(());
        }
        if format.is_some() {
            return Err("Open the copy menu first");
        }
        let slot = &blocks.slots[id];
        let current = slot
            .result
            .as_ref()
            .filter(|r| r.error.is_none())
            .ok_or("No files")?;
        let loading = Arc::new(());
        let menu = CopyMenu {
            loading: Arc::downgrade(&loading),
            row,
            job: Arc::new(()),
            results: None,
            changed: false,
        };
        let stamp = Arc::downgrade(&menu.job);
        let query = slot.query.clone();
        let order = slot.order;
        blocks.sort_menu = None;
        // A single page already contains all paths. Otherwise collect the ordered
        // list on demand without building another page of document excerpts.
        if current.files == 0 || (current.files == current.groups.len() && slot.offset == 0) {
            let paths = current.groups.iter().map(|g| g.path.clone()).collect();
            let mut results = Results::default();
            results.files = current.files;
            results.paths = paths;
            blocks.copy = Some(CopyMenu {
                results: Some(results),
                ..menu
            });
            cx.notify();
            return Ok(());
        }
        blocks.copy = Some(menu);
        cx.notify();
        let cancel = stamp.clone();
        let work = cx.background_executor().spawn(async move {
            let result = engine.find_request(
                &vault,
                SearchRequest {
                    excluded: &rules,
                    order: Some(order),
                    ..SearchRequest::new(&query, usize::MAX, false)
                },
                || cancel.strong_count() == 0,
                |_| {},
            );
            (vault, result, rules)
        });
        cx.spawn(async move |desk, cx| {
            let (vault, result, rules) = work.await;
            drop(loading);
            let _ = desk.update(cx, |s, cx| {
                cx.notify();
                if !Arc::ptr_eq(&s.v, &vault)
                    || !s.workspace.search_enabled
                    || s.workspace.search.excluded != rules
                {
                    return;
                }
                let Some(blocks) = s.host_queries(host) else {
                    return;
                };
                let Some(menu) = blocks
                    .copy
                    .as_mut()
                    .filter(|m| stamp.ptr_eq(&Arc::downgrade(&m.job)))
                else {
                    return;
                };
                let slot = &blocks.slots[id];
                let matches = slot.result.as_ref().is_some_and(|r| {
                    result.error.is_none()
                        && r.path_digest.is_some()
                        && r.path_digest == result.path_digest
                        && r.files == result.paths.len()
                        && r.total == result.total
                        && r.groups.iter().map(|g| &g.path).eq(result
                            .paths
                            .iter()
                            .skip(slot.offset)
                            .take(SIZE))
                });
                menu.changed = !matches;
                menu.results = matches.then_some(result);
            });
        })
        .detach();
        Ok(())
    }
}
