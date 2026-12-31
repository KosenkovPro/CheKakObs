use super::PdfTarget;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

type Stamp = (u64, SystemTime);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Version {
    bytes: u64,
    modified: (u64, u32),
}

impl Version {
    fn capture(stamp: Option<Stamp>) -> Option<Self> {
        let (bytes, time) = stamp?;
        let d = time.duration_since(UNIX_EPOCH).ok()?;
        Some(Self {
            bytes,
            modified: (d.as_secs(), d.subsec_nanos()),
        })
    }
    fn matches(&self, stamp: Option<Stamp>) -> bool {
        stamp.is_some_and(|(bytes, time)| {
            bytes == self.bytes
                && time
                    .duration_since(UNIX_EPOCH)
                    .is_ok_and(|d| (d.as_secs(), d.subsec_nanos()) == self.modified)
        })
    }
}

/// Positions refer to rows in the thumbnail list or the folded outline.
/// Only indices are persisted, never PDF titles or extracted text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PdfListPosition {
    pub page: u32,
    pub row: u32,
    pub fraction: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PdfSidebarState {
    version: Version,
    pub open: bool,
    pub outline: bool,
    pub thumbnails: Option<PdfListPosition>,
    pub sections: Option<PdfListPosition>,
    pub collapsed: Vec<u16>,
}

impl PdfSidebarState {
    pub fn new(stamp: Option<Stamp>) -> Option<Self> {
        Some(Self {
            version: Version::capture(stamp)?,
            open: false,
            outline: false,
            thumbnails: None,
            sections: None,
            collapsed: Vec::new(),
        })
    }

    pub fn matches(&self, stamp: Option<Stamp>) -> bool {
        self.version.matches(stamp)
    }

    pub(crate) fn valid(&self) -> bool {
        let valid = |pos: PdfListPosition| pos.page > 0 && pos.fraction < 1000;
        self.version.modified.1 < 1_000_000_000
            && self
                .thumbnails
                .is_none_or(|p| valid(p) && p.row < 999_999_999)
            && self.sections.is_none_or(|p| valid(p) && p.row < 5000)
            && self.collapsed.len() <= 5000
            && self.collapsed.iter().all(|i| *i < 5000)
            && self.collapsed.windows(2).all(|pair| pair[0] < pair[1])
    }
}

// Exact byte offsets are internal to the extracted UTF-8 layer. Keep a
// fingerprint of that layer, never the selected document text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PdfTextSelection {
    version: Version,
    page: u32,
    start: u32,
    end: u32,
    digest: [u8; 32],
}

impl PdfTextSelection {
    pub fn capture(
        hit: &crate::PdfHit,
        layer: &crate::PdfText,
        stamp: Option<Stamp>,
    ) -> Option<Self> {
        if layer.text.get(hit.range.clone())?.trim().is_empty()
            || layer.rects(hit.range.clone()).is_empty()
        {
            return None;
        }
        let selection = Self {
            version: Version::capture(stamp)?,
            page: hit.page,
            start: hit.range.start.try_into().ok()?,
            end: hit.range.end.try_into().ok()?,
            digest: *blake3::hash(layer.text.as_bytes()).as_bytes(),
        };
        selection.valid().then_some(selection)
    }

    pub(crate) fn valid(&self) -> bool {
        self.page > 0
            && self.start < self.end
            && self.end <= (1 << 20) + 4
            && self.version.modified.1 < 1_000_000_000
    }

    pub fn page(&self) -> u32 {
        self.page
    }

    pub fn matches(&self, stamp: Option<Stamp>) -> bool {
        self.version.matches(stamp)
    }

    pub fn restore(&self, pages: &[crate::PdfText], stamp: Option<Stamp>) -> Option<crate::PdfHit> {
        if !self.valid() || !self.matches(stamp) {
            return None;
        }
        let layer = pages.get(self.page as usize - 1)?;
        self.restore_page(self.page, layer, stamp)
    }

    pub fn restore_page(
        &self,
        page: u32,
        layer: &crate::PdfText,
        stamp: Option<Stamp>,
    ) -> Option<crate::PdfHit> {
        if self.page != page || !self.valid() || !self.matches(stamp) {
            return None;
        }
        let hit = crate::PdfHit {
            page: self.page,
            range: self.start as usize..self.end as usize,
        };
        (Self::capture(&hit, layer, stamp)? == *self).then_some(hit)
    }
}

// A manually drawn rectangle belongs to the current page. Its normalized
// coordinates are distinct from the PDF point coordinates used by links.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PdfRegion {
    version: Version,
    rect: [u16; 4],
}

impl PdfRegion {
    pub fn capture(rect: [u16; 4], stamp: Option<Stamp>) -> Option<Self> {
        let region = Self {
            version: Version::capture(stamp)?,
            rect,
        };
        region.valid().then_some(region)
    }

    pub(crate) fn valid(&self) -> bool {
        self.version.modified.1 < 1_000_000_000
            && self.rect[0] < self.rect[2]
            && self.rect[1] < self.rect[3]
    }

    pub fn restore(&self, stamp: Option<Stamp>) -> Option<[u16; 4]> {
        (self.valid() && self.version.matches(stamp)).then_some(self.rect)
    }
}

// The tab owns the path and current page. The fragment keeps the page it
// referred to even after the reader moves elsewhere in the same document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PdfLink {
    version: Version,
    page: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    area: Option<[i64; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selection: Option<[u32; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    annotation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
}

impl PdfLink {
    pub fn capture(t: &PdfTarget, stamp: Option<Stamp>) -> Option<Self> {
        let page = t
            .area
            .map(|v| v.0)
            .or_else(|| t.selection.map(|v| v.0))
            .or_else(|| t.annotation.as_ref().map(|v| v.0))
            .unwrap_or(t.page);
        let link = Self {
            version: Version::capture(stamp)?,
            page,
            area: t.area.map(|v| v.1),
            selection: t.selection.map(|v| v.1),
            annotation: t.annotation.as_ref().map(|v| v.1.clone()),
            color: t.color,
            width: t.width,
            height: t.height,
        };
        link.valid().then_some(link)
    }

    pub(crate) fn valid(&self) -> bool {
        self.page > 0
            && self.version.modified.1 < 1_000_000_000
            && (self.area.is_some()
                || self.selection.is_some()
                || self.annotation.is_some()
                || self.color.is_some()
                || self.width.is_some()
                || self.height.is_some())
            && self.area.is_none_or(|a| {
                a[0] < a[2]
                    && a[1] < a[3]
                    && a.iter().all(|n| n.unsigned_abs() <= 1_000_000_000_000)
            })
            && self.selection.is_none_or(|s| s[..2] < s[2..])
            && self.annotation.as_ref().is_none_or(|id| {
                !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)
            })
            && self.color.is_none_or(|c| c <= 0xffffff)
            && [self.width, self.height]
                .into_iter()
                .flatten()
                .all(|n| (1..=8192).contains(&n))
    }

    pub fn matches(&self, stamp: Option<Stamp>) -> bool {
        self.version.matches(stamp)
    }

    pub fn page(&self) -> u32 {
        self.page
    }
}

impl crate::PdfState {
    pub fn target(&self, stamp: Option<Stamp>) -> PdfTarget {
        let mut t = PdfTarget::new(self.path.clone());
        t.page = self.page;
        if let Some(link) = self.link.as_ref().filter(|l| l.valid() && l.matches(stamp)) {
            t.area = link.area.map(|v| (link.page, v));
            t.selection = link.selection.map(|v| (link.page, v));
            t.annotation = link.annotation.clone().map(|v| (link.page, v));
            t.color = link.color;
            t.width = link.width;
            t.height = link.height;
        }
        t
    }
}
