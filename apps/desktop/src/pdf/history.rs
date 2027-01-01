//! In-memory navigation for explicit PDF jumps. Scrolling does not add entries.
use super::*;

const LIMIT: usize = 64;

#[derive(Clone, Debug, PartialEq)]
enum Selection {
    None,
    Region(Option<[u16; 4]>),
    Manual(vault::PdfTextSelection),
    Imported,
}

#[derive(Clone, Debug, PartialEq)]
struct Place {
    annotations: bool,
    selection: Selection,
    search: Option<find::History>,
    target: PdfTarget,
    zoom: i32,
    scroll: [u16; 2],
    width_top: Option<u16>,
    continuous: bool,
    spread: vault::PdfSpread,
}

#[derive(Default)]
pub(super) struct Trail {
    stamp: Stamp,
    parked: Option<Place>,
    back: Vec<Place>,
    forward: Vec<Place>,
}

impl Trail {
    fn record(&mut self, place: Place) {
        self.forward.clear();
        if self.back.last() != Some(&place) {
            if self.back.len() == LIMIT {
                self.back.remove(0);
            }
            self.back.push(place);
        }
    }

    fn step(&mut self, current: Place, forward: bool) -> Option<Place> {
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        let next = from.pop()?;
        to.push(current);
        Some(next)
    }
}

impl Pdf {
    pub(crate) fn prune_history(&mut self) {
        self.history
            .retain(|path, _| self.tabs.iter().any(|tab| &tab.path == path));
    }

    fn place(&self) -> Option<(Place, Stamp)> {
        let target = self.active.as_ref()?;
        let cached = self.cache.get(&key(target))?;
        cached.result.as_ref().ok()?;
        cached.stamp?;
        Some((
            Place {
                annotations: self.browse_annotations,
                selection: if let Some(region) = &self.region {
                    Selection::Region(region.selected())
                } else if let Some(manual) = self.find.as_ref().and_then(|f| f.manual.clone()) {
                    Selection::Manual(manual)
                } else if target.selection.is_some_and(|(page, _)| {
                    self.find.as_ref().and_then(find::Find::selection_page) == Some(page)
                }) {
                    Selection::Imported
                } else {
                    Selection::None
                },
                search: self.find.as_ref().and_then(find::Find::history),
                target: target.clone(),
                zoom: self.zoom,
                scroll: self.position(),
                width_top: self.width_top(),
                continuous: self.continuous(),
                spread: self.spread(),
            },
            cached.stamp,
        ))
    }

    pub(super) fn park_history(&mut self) {
        let Some((mut place, stamp)) = self.place() else {
            if let Some(t) = &self.active
                && let Some(trail) = self.history.get_mut(&t.path)
            {
                trail.parked = None;
            }
            return;
        };
        place.search = None;
        let trail = self.history.entry(place.target.path.clone()).or_default();
        if trail.stamp != stamp {
            *trail = Trail {
                stamp,
                ..Default::default()
            };
        }
        trail.parked = Some(place);
    }

    pub(super) fn enter_history(&mut self, path: &str, stamp: Stamp, resume: bool) {
        let Some(trail) = self.history.get_mut(path) else {
            return;
        };
        if trail.stamp != stamp {
            self.history.remove(path);
            return;
        }
        if let Some(place) = trail.parked.take()
            && !resume
        {
            trail.record(place);
            self.history_epoch = self.history_epoch.wrapping_add(1);
        }
    }

    pub(super) fn record_jump(&mut self) {
        let Some((place, stamp)) = self.place() else {
            return;
        };
        let trail = self.history.entry(place.target.path.clone()).or_default();
        if trail.stamp != stamp {
            *trail = Trail {
                stamp,
                ..Default::default()
            };
        }
        trail.record(place);
        self.history_epoch = self.history_epoch.wrapping_add(1);
    }

    pub(super) fn history_available(&self, forward: bool) -> bool {
        let Some(t) = &self.active else { return false };
        let Some(trail) = self.history.get(&t.path) else {
            return false;
        };
        let list = if forward { &trail.forward } else { &trail.back };
        !list.is_empty()
            && self
                .cache
                .get(&key(t))
                .is_some_and(|p| p.result.is_ok() && p.stamp == trail.stamp)
    }
}

impl Desk {
    pub(super) fn pdf_history_step(
        &mut self,
        forward: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((current, stamp)) = self.pdf.place() else {
            return;
        };
        let path = current.target.path.clone();
        let Some(trail) = self.pdf.history.get_mut(&path) else {
            return;
        };
        if trail.stamp != stamp || self.v.pdf_stamp(&path) != stamp {
            self.pdf.history.remove(&path);
            self.pdf.message = self
                .appearance
                .language
                .text(
                    "PDF изменился. История переходов сброшена",
                    "PDF changed. Navigation history cleared",
                )
                .into();
            cx.notify();
            return;
        }
        let Some(place) = trail.step(current, forward) else {
            return;
        };
        self.pdf.history_epoch = self.pdf.history_epoch.wrapping_add(1);
        let page = place.target.page;
        let same_page = self.pdf.active.as_ref().is_some_and(|t| t.page == page);
        self.set_pdf_page(page, w, cx);
        if same_page {
            // Invalidate queued clicks and reveal the restored row in the list.
            self.pdf.reset_marks();
        }
        self.pdf.browse_annotations = place.annotations;
        // A text layer loaded for another fragment must not supply its old
        // coordinates when stepping between two links on the same page.
        if let Some(find) = &self.pdf.find
            && !place.search.as_ref().is_some_and(|s| find.same_search(s))
            && find.input.read(cx).value().is_empty()
            && (find.selection_page().is_some()
                || find.pending
                || matches!(&place.selection, Selection::Manual(_) | Selection::Imported))
        {
            self.pdf.find = None;
        }
        let mut manual = None;
        let mut imported = None;
        self.pdf.region = match place.selection {
            Selection::Region(rect) => {
                self.pdf.find = None;
                Some(rect.map(region::Region::from_rect).unwrap_or_default())
            }
            Selection::Manual(saved) => {
                manual = Some(saved);
                None
            }
            Selection::Imported => {
                imported = place.target.selection;
                None
            }
            Selection::None => {
                if place.target.annotation().is_some() && place.search.is_none() {
                    self.pdf.find = None;
                }
                None
            }
        };
        if let Some(tab) = self
            .pdf
            .tabs
            .iter_mut()
            .find(|t| t.active && t.path == path)
        {
            tab.link = vault::PdfLink::capture(&place.target, stamp);
            tab.continuous = place.continuous;
            tab.spread = place.spread;
            tab.page = page;
            tab.region = self
                .pdf
                .region
                .as_ref()
                .and_then(region::Region::selected)
                .and_then(|rect| vault::PdfRegion::capture(rect, stamp));
            tab.text_selection = manual.clone();
        }
        self.pdf.active = Some(place.target);
        if self.pdf.find.is_none() && (manual.is_some() || imported.is_some()) {
            self.open_text_layer(imported, manual, w, cx);
        }
        if let Some(find) = self.pdf.find.as_mut() {
            find.restore_history(page, place.search);
        }
        self.pdf.zoom = place.zoom;
        self.pdf.zoom_remainder = 0.;
        self.pdf.reveal_mark.set(false);
        let [x, y] = place.scroll.map(|v| px(-f32::from(v)));
        self.pdf.scroll.set_offset(point(x, y));
        self.pdf.width_anchor.set(
            place
                .width_top
                .map(|y| (page, 0., f32::from(y) / f32::from(u16::MAX))),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(page: u32) -> Place {
        let mut target = PdfTarget::new("Lab.pdf".into());
        target.page = page;
        Place {
            annotations: false,
            selection: Selection::None,
            search: None,
            target,
            zoom: vault::PdfState::FIT_WIDTH,
            scroll: [0, 100],
            width_top: Some(2000),
            continuous: true,
            spread: Default::default(),
        }
    }

    #[test]
    fn following_a_link_records_the_parked_position_only_for_the_same_file_version() {
        let mut pdf = Pdf::default();
        let stamp = Some((128, std::time::UNIX_EPOCH));
        pdf.history.insert(
            "Lab.pdf".into(),
            Trail {
                stamp,
                parked: Some(place(3)),
                ..Default::default()
            },
        );
        pdf.enter_history("Lab.pdf", stamp, true);
        let trail = pdf.history.get_mut("Lab.pdf").unwrap();
        assert!(trail.back.is_empty());
        trail.parked = Some(place(7));
        pdf.enter_history("Lab.pdf", stamp, false);
        assert_eq!(pdf.history["Lab.pdf"].back, vec![place(7)]);
        pdf.enter_history("Lab.pdf", Some((129, std::time::UNIX_EPOCH)), false);
        assert!(pdf.history.is_empty());
    }

    #[test]
    fn history_distinguishes_annotations_and_regions_at_the_same_offset() {
        let mut trail = Trail::default();
        let mut area = place(2);
        area.selection = Selection::Region(Some([100, 200, 300, 400]));
        let mut a = place(2);
        a.annotations = true;
        a.target.annotation = Some((2, "101R".into()));
        let mut b = a.clone();
        b.target.annotation = Some((2, "102R".into()));
        trail.record(area.clone());
        trail.record(a.clone());
        assert_eq!(trail.step(b.clone(), false), Some(a.clone()));
        assert_eq!(trail.step(a.clone(), false), Some(area.clone()));
        assert_eq!(trail.step(area, true), Some(a.clone()));
        assert_eq!(trail.step(a, true), Some(b));
    }

    #[test]
    fn history_keeps_same_page_offsets_and_discards_abandoned_branch() {
        let mut trail = Trail::default();
        for n in 1..=90 {
            trail.record(place(n));
        }
        assert_eq!(trail.back.len(), LIMIT);
        let mut second = place(90);
        second.width_top = Some(4000);
        second.scroll = [0, 200];
        assert_eq!(trail.step(second.clone(), false), Some(place(90)));
        assert_eq!(trail.step(place(90), true), Some(second.clone()));
        assert_eq!(trail.step(second, false), Some(place(90)));
        trail.record(place(90));
        assert_eq!(trail.step(place(2), true), None);
        assert_eq!(trail.step(place(2), false), Some(place(90)));
    }
}
