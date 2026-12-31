use super::*;
use sha2::{Digest, Sha256};
use vault::{CatalogPosition, OutlineState};

fn fingerprint(s: &str) -> [u8; 32] {
    Sha256::digest(s.as_bytes()).into()
}

impl CatalogPanel {
    pub(crate) fn snapshot_position(&self) -> Option<CatalogPosition> {
        let Some(Ok(data)) = &self.data else {
            return self.parked.clone();
        };
        let scroll_y = (-f32::from(self.scroll.offset().y)).round() as u32;
        if self.cursor.selected.is_none()
            && self.expanded.is_none()
            && self.page == 0
            && self.unused_limit <= PAGE
            && scroll_y == 0
        {
            return None;
        }
        let (selected, unused) = match self.anchor() {
            Some(navigation::Anchor::Key(name, file)) => (
                Some((fingerprint(&name), file.as_deref().map(fingerprint))),
                None,
            ),
            Some(navigation::Anchor::Unused(name)) => (None, Some(fingerprint(&name))),
            None => (None, None),
        };
        let expanded = self.expanded.and_then(|(i, start)| {
            let key = data.keys.get(i)?;
            Some((fingerprint(&key.folded), fingerprint(key.files.get(start)?)))
        });
        let saved = CatalogPosition {
            page_start: self.page,
            unused_limit: self.unused_limit.clamp(PAGE, OutlineState::MAX_ROWS),
            scroll_y: scroll_y.min(OutlineState::MAX_SCROLL),
            selected,
            unused,
            expanded,
        };
        saved.valid().then_some(saved)
    }

    pub(super) fn restore_position(&mut self, saved: CatalogPosition) {
        let Some(Ok(data)) = self.data.as_ref() else {
            return;
        };
        if !saved.valid() {
            return;
        }
        let base = data.keys.len();
        self.page = saved.page_start.min(self.indices.len().saturating_sub(1)) / PAGE * PAGE;
        self.unused_limit = saved
            .unused_limit
            .min(self.unused.len().div_ceil(PAGE) * PAGE)
            .max(PAGE);
        let find_key = |name| {
            self.indices.iter().enumerate().find_map(|(rank, &i)| {
                let key = &data.keys[i];
                (fingerprint(&key.folded) == name).then_some((rank, i, key))
            })
        };
        if let Some((name, path)) = saved.expanded
            && let Some((rank, i, key)) = find_key(name)
            && let Some(start) = key.files.iter().position(|p| fingerprint(p) == path)
        {
            self.page = rank / PAGE * PAGE;
            self.expanded = Some((i, start / FILES * FILES));
        }
        if let Some((name, path)) = saved.selected
            && let Some((rank, _, key)) = find_key(name)
        {
            // A missing file must never transfer selection to a different file.
            let file =
                path.and_then(|target| key.files.iter().position(|p| fingerprint(p) == target));
            if path.is_none() || file.is_some() {
                self.select_key(rank, file);
            }
        } else if let Some(name) = saved.unused
            && let Some(i) = self.unused.iter().position(|s| fingerprint(s) == name)
        {
            self.select_unused(base, i);
        }
        if self.page == saved.page_start {
            self.scroll
                .set_offset(point(px(0.), -px(saved.scroll_y as f32)));
        }
    }
}
