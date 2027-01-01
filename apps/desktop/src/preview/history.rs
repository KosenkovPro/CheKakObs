use super::*;
use card::Destination;

#[derive(Default)]
pub(super) struct History {
    pub(super) back: Vec<Entry>,
    pub(super) forward: Vec<Entry>,
    restoring: Option<Entry>,
}

pub(super) struct Entry {
    target: PreviewTarget,
    page: usize,
    offset: Point<Pixels>,
    fingerprint: Option<[u8; 32]>,
    folds: Vec<(usize, bool, Option<bool>)>,
}

fn fingerprint(data: &Content) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    let mut add = |s: &str| {
        hash.update(s.len().to_le_bytes());
        hash.update(s.as_bytes());
    };
    add(&data.path);
    add(&data.pages.start.to_string());
    add(&data.text);
    if let Some(canvas) = &data.canvas {
        add(&canvas.revision);
    }
    for line in &data.lines {
        add(&line.text);
        add(&line.source_row.to_string());
    }
    if let Some(base) = &data.base {
        add(&base.revision);
        add(&base.index.to_string());
        for row in &base.rows {
            add(&row.path);
            for cell in &row.cells {
                add(cell);
            }
        }
    }
    hash.finalize().into()
}

impl Entry {
    fn capture(h: &Hover) -> Self {
        let data = h.result.as_ref().and_then(|r| r.as_ref().ok());
        Self {
            target: h.target.clone(),
            offset: h.scroll.offset(),
            page: data.map_or(0, |d| d.pages.index),
            fingerprint: data.map(fingerprint),
            folds: data
                .into_iter()
                .flat_map(|d| d.lines.iter().enumerate())
                .filter_map(|(i, line)| {
                    let fold = line.callout.as_ref().and_then(|c| c.fold);
                    (line.layout.fold_end.is_some() || fold.is_some()).then_some((
                        i,
                        line.layout.folded,
                        fold,
                    ))
                })
                .collect(),
        }
    }
}

impl Hover {
    pub(super) fn restore_preview(&mut self, data: &mut vault::Result<Content>) {
        let Some(entry) = self.history.restoring.take() else {
            return;
        };
        let Ok(data) = data else { return };
        if entry.fingerprint != Some(fingerprint(data)) {
            return;
        }
        for (i, folded, fold) in entry.folds {
            if let Some(line) = data.lines.get_mut(i) {
                line.layout.folded = folded;
                if let Some(c) = &mut line.callout {
                    c.fold = fold;
                }
            }
        }
        if data.base.is_none() {
            data.pages.refresh(&data.lines);
        }
        data.pages.index = entry.page.min(data.pages.count() - 1);
        self.scroll.set_offset(entry.offset);
    }
}

impl Destination {
    pub(super) fn preview_target(&self) -> Option<PreviewTarget> {
        match self {
            Self::Target(t) => Some(t.clone()),
            Self::Resolved(path, f) if f.is_empty() => {
                Some(PreviewTarget::File(path.clone(), None))
            }
            Self::Resolved(path, f) if f.starts_with('#') => {
                Some(PreviewTarget::Fragment(path.clone(), f.clone()))
            }
            _ => None,
        }
    }
}

impl Desk {
    pub(super) fn travel_preview(
        &mut self,
        dest: Option<Destination>,
        forward: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let h = self
            .hover
            .as_ref()
            .filter(|h| !h.moving() && h.result.is_some() && h.valid(self, cx))
            .ok_or("Wait for the current preview")?;
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
            || !self.workspace.page_preview
        {
            return Err("Preview unavailable");
        }
        if let Some(Ok(data)) = &h.result
            && let Some(base) = &data.base
            && dest.is_some()
            && self.v.base_changed(&data.path, &base.revision)
        {
            return Err("Base changed. Reopen preview");
        }
        let h = self.hover.as_mut().ok_or("Preview closed")?;
        let current = Entry::capture(h);
        let target = if let Some(dest) = dest {
            let target = dest.preview_target().ok_or("Choose a local link")?;
            if target == h.target {
                return Err("Already showing this target");
            }
            h.history.forward.clear();
            if h.history.back.len() >= 32 {
                h.history.back.remove(0);
            }
            h.history.back.push(current);
            target
        } else {
            let (from, to) = if forward {
                (&mut h.history.forward, &mut h.history.back)
            } else {
                (&mut h.history.back, &mut h.history.forward)
            };
            let entry = from.pop().ok_or("No preview history in this direction")?;
            to.push(current);
            let target = entry.target.clone();
            h.history.restoring = Some(entry);
            target
        };
        h.release_content(cx);
        h.pinned = true;
        h.target = target;
        h.serial = next_serial();
        h.generation = Arc::new(());
        h.snapshots.clear();
        h.scroll = ScrollHandle::new();
        h.tables = Default::default();
        h._task = Self::preview_task(self.v.clone(), h.target.clone(), &h.generation, false, cx);
        cx.notify();
        Ok(())
    }
}
