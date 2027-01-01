use super::*;

#[derive(Clone, Copy, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchBuild {
    pub total: usize,
    pub visited: usize,
    pub indexed: usize,
    pub excluded: usize,
    pub unreadable: usize,
    pub changed: usize,
    pub over_limit: usize,
}

impl SearchIndex {
    /// Build privately, leaving ordinary queries and invalidation live.
    /// No source bytes or signatures are persisted to disk.
    pub fn rebuild(
        &self,
        v: &Vault,
        excluded: &str,
        cancel: impl Fn() -> bool,
        mut progress: impl FnMut(SearchBuild),
    ) -> Result<Option<SearchBuild>> {
        let rules = crate::Exclusions::parse(excluded)?;
        let epoch = self.write_epoch();
        let mut report = SearchBuild {
            total: v.paths.len() + v.canvases.len(),
            ..Default::default()
        };
        let mut state = State {
            root: v.root.clone(),
            generation: 1,
            ..Default::default()
        };
        let mut last = Instant::now();
        let mut reads = 0;
        progress(report);
        for path in v.paths.iter().chain(&v.canvases) {
            if cancel() {
                return Ok(None);
            }
            if last.elapsed() >= Duration::from_millis(150) {
                progress(report);
                last = Instant::now();
            }
            report.visited += 1;
            if rules.matches(path) {
                report.excluded += 1;
                continue;
            }
            if report.indexed >= MAX_FILES {
                report.over_limit += 1;
                continue;
            }
            let stamp = || Stamp::current(v, path);
            let Some(before) = stamp() else {
                report.unreadable += 1;
                continue;
            };
            // Huge notes always go through the ordinary matcher. Never load
            // them here just to store an all-ones signature.
            if before.size > MAX_INPUT as u64 && !v.is_board(path) {
                report.over_limit += 1;
                continue;
            }
            reads += 1;
            let Some(doc) = v.search_document(path, false) else {
                report.unreadable += 1;
                continue;
            };
            if stamp() != Some(before) {
                report.changed += 1;
                continue;
            }
            if doc.text.len() > MAX_INPUT {
                report.over_limit += 1;
                continue;
            }
            let mask = Mask::new(&doc.text, &mut state.fold);
            state.documents.insert(
                path.clone(),
                Document {
                    stamp: before,
                    built: Instant::now(),
                    generation: 1,
                    mask,
                    content: Some(blake3::hash(doc.text.as_bytes())),
                },
            );
            report.indexed += 1;
        }
        progress(report);
        if cancel() {
            return Ok(None);
        }
        let mut current = self.0.lock().unwrap();
        if cancel() {
            return Ok(None);
        }
        // Searches can drain pending.paths while this worker runs. The panel
        // change log still remembers every affected path since our snapshot.
        let mut pending = self.2.pending.lock().unwrap();
        if pending.panels.reset_at > epoch {
            return Err("Индекс изменился во время перестроения. Повторите команду".into());
        }
        for (path, changed) in &pending.panels.latest {
            if *changed > epoch && state.documents.remove(path.as_ref()).is_some() {
                report.changed += 1;
                report.indexed -= 1;
            }
        }
        if cancel() {
            return Ok(None);
        }
        state.stats = SearchStats {
            indexed: report.indexed,
            reads,
            signature_bytes: report.indexed * std::mem::size_of::<Mask>(),
            ..Default::default()
        };
        let old = std::mem::replace(&mut *current, state);
        let reset_at = self
            .2
            .epoch
            .fetch_add(1, std::sync::atomic::Ordering::Release)
            + 1;
        *pending = PendingWrites {
            panels: Arc::new(PanelChanges {
                reset_at,
                ..Default::default()
            }),
            ..Default::default()
        };
        drop(pending);
        drop(current);
        drop(old);
        Ok(Some(report))
    }
}
