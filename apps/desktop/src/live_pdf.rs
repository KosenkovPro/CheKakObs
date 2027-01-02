//! Live Preview PDF state belongs to one editor and one Markdown occurrence.
//! Paging changes the preview only. The source link retains its original page.
type PdfWatch = (WeakEntity<Desk>, Option<Range<usize>>, Vec<Range<usize>>);

use super::*;
use std::cell::Cell;
use vault::PdfTarget;

// The writer and its mirrors share parsed targets, never their view state.
#[derive(Default)]
pub(crate) struct PageState {
    text: Option<Rope>,
    writer: Option<Rope>,
    path: String,
    vault: std::sync::Weak<vault::Vault>,
    hidden: std::collections::BTreeMap<usize, u32>,
    watch: Option<PdfWatch>,
}

impl PageState {
    pub(super) fn observe(&self, editor: &Entity<EditorState>, cx: &mut App) {
        let field = editor.read(cx);
        if let Some((desk, viewport, active)) = &self.watch
            && (field.visible_row_range() != *viewport
                || !self
                    .text
                    .as_ref()
                    .is_some_and(|text| ropes_are_instances(text, field.text()))
                || field
                    .selections()
                    .into_iter()
                    .map(|(r, _)| lines(field.text(), r))
                    .ne(active.iter().cloned()))
            && let Some(owner) = desk.upgrade()
        {
            cx.notify(owner.entity_id());
        }
    }
}

pub(crate) struct Slot {
    pub(crate) row: usize,
    pub(crate) marker: usize,
    owner: WeakEntity<Desk>,
    editor: EntityId,
    pub(crate) parent: AnyWindowHandle,
    source: Rope,
    link: vault::Result<PdfTarget>,
    pub(crate) page: Cell<u32>,
}

impl Slot {
    pub(crate) fn original_page(&self) -> Option<u32> {
        self.link.as_ref().ok().map(|v| v.page)
    }

    pub(crate) fn note(&self, s: &Desk) -> Option<String> {
        s.pdf_editors()
            .find(|e| e.e.entity_id() == self.editor)
            .map(|e| e.path.to_owned())
    }
    pub(crate) fn target(&self) -> Option<PdfTarget> {
        let mut target = self.link.as_ref().ok()?.clone();
        target.page = self.page.get();
        Some(target)
    }
    pub(crate) fn height(&self) -> f32 {
        self.link
            .as_ref()
            .map_or(54., |t| t.height.unwrap_or(420) as f32 + 52.)
    }
    pub(crate) fn valid(&self, s: &Desk, cx: &App) -> bool {
        s.live_for(self.editor)
            && s.pdf_editors().any(|v| {
                if v.reading || v.e.entity_id() != self.editor {
                    return false;
                }
                let state = v.e.read(cx);
                if state.is_composing() || !ropes_are_instances(state.text(), &self.source) {
                    return false;
                }
                let pages = v.media.pdf_state.borrow();
                if pages.path != v.path || !pages.vault.ptr_eq(&Arc::downgrade(&s.v)) {
                    return false;
                }
                if let Some(link) = v.linked {
                    let Some(tab) = s.link_source(link.source) else {
                        return false;
                    };
                    let writer = tab.e.read(cx);
                    if tab.opening
                        || tab.conflict.is_some()
                        || writer.is_composing()
                        || !pages
                            .writer
                            .as_ref()
                            .is_some_and(|t| ropes_are_instances(t, writer.text()))
                        || link.inline_preview(cx) != Some(true)
                        || state.selections().into_iter().any(|(r, _)| {
                            let text = state.text();
                            lines(text, r).contains(&text.line_to_byte_idx(self.row, LineType::LF))
                        })
                    {
                        return false;
                    }
                }
                let slots = v.media.pdfs.borrow();
                slots
                    .binary_search_by_key(&self.marker, |p| p.marker)
                    .is_ok_and(|i| std::ptr::eq(slots[i].as_ref(), self))
            })
    }

    pub(crate) fn panel(self: &Rc<Self>, cx: &mut App) -> Option<AnyElement> {
        self.owner
            .update(cx, |s, cx| {
                if !self.valid(s, cx) {
                    return None;
                }
                let Some(target) = self.target() else {
                    return Some(
                        div()
                            .id(("pdf-error", self.marker))
                            .w_full()
                            .text_sm()
                            .p_2()
                            .truncate()
                            .child(self.link.as_ref().unwrap_err().clone())
                            .into_any_element(),
                    );
                };
                Some(
                    s.pdf_card(
                        &target,
                        self.marker,
                        crate::pdf::InlineHost::Editor(Rc::downgrade(self)),
                        cx,
                    )
                    .into_any_element(),
                )
            })
            .ok()
            .flatten()
    }
}

// Detached editors have no PaneTarget. Only the selected tab in each
// window contributes pages, even if the main pane also reads that note.
pub(crate) struct PdfEditor<'a> {
    path: &'a str,
    live: &'a Index,
    pub(crate) e: Entity<EditorState>,
    media: Rc<live_media::Media>,
    linked: Option<&'a crate::popout::linked::Linked>,
    reading: bool,
}
impl Desk {
    pub(crate) fn pdf_editors(&self) -> impl Iterator<Item = PdfEditor<'_>> {
        self.media_views()
            .map(|(_, v)| PdfEditor {
                path: v.path,
                live: v.live,
                e: v.e.clone(),
                media: v.live.1.clone(),
                linked: None,
                reading: v.reading,
            })
            .chain(self.visible_mirrors().filter_map(|link| {
                let tab = self.link_source(link.source)?;
                let cards = link.cards()?;
                Some(PdfEditor {
                    path: &tab.n.path,
                    live: &tab.live,
                    e: cards.editor.clone(),
                    media: cards.media.clone(),
                    linked: Some(link),
                    reading: false,
                })
            }))
    }

    pub(crate) fn sync_pdf_editors(&self, parent: AnyWindowHandle, cx: &mut Context<Self>) {
        for editor in self.pdf_editors() {
            if editor.sync_pdf_slots(self, parent, cx) {
                editor.e.update(cx, |e, cx| e.refresh_spacers(cx));
            }
        }
    }
}
impl MirrorCards {
    pub(crate) fn live_pdf_slots(&self) -> Vec<Rc<Slot>> {
        self.media.pdfs.borrow().clone()
    }
}
impl Surface<'_> {
    pub(crate) fn live_pdf_slots(&self) -> Vec<Rc<Slot>> {
        self.live.1.pdfs.borrow().clone()
    }
}
impl PdfEditor<'_> {
    pub(super) fn sync_pdf_slots(
        &self,
        s: &Desk,
        parent: AnyWindowHandle,
        cx: &Context<Desk>,
    ) -> bool {
        let mut slots = self.media.pdfs.borrow_mut();
        let mut pages = self.media.pdf_state.borrow_mut();
        let state = self.e.read(cx);
        let mut cache = self.live.0.borrow_mut();
        let Some(snapshot) = cache.as_mut().filter(|p| {
            s.live_for(self.e.entity_id())
                && !self.reading
                && !state.is_composing()
                && match self.linked {
                    None => ropes_are_instances(&p.source, state.text()),
                    Some(link) => {
                        p.projected
                            && link.inline_preview(cx) == Some(true)
                            && s.link_source(link.source).is_some_and(|t| {
                                !t.opening
                                    && t.conflict.is_none()
                                    && !t.e.read(cx).is_composing()
                                    && ropes_are_instances(&p.source, t.e.read(cx).text())
                            })
                    }
                }
        }) else {
            let changed = !slots.is_empty();
            slots.clear();
            *pages = PageState::default();
            return changed;
        };
        snapshot.media.resolve(&s.v, self.path, &snapshot.tables);
        let same_text = pages
            .text
            .as_ref()
            .is_some_and(|r| ropes_are_instances(r, state.text()));
        let same_writer = pages
            .writer
            .as_ref()
            .is_some_and(|r| ropes_are_instances(r, &snapshot.source));
        if snapshot.media.pdfs.is_empty()
            || (self.linked.is_some()
                && !(same_text && same_writer)
                && state.text() != &snapshot.source)
        {
            let changed = !slots.is_empty();
            slots.clear();
            *pages = PageState::default();
            return changed;
        }
        let same_origin = pages.vault.ptr_eq(&Arc::downgrade(&s.v)) && pages.path == self.path;
        if !same_text || !same_origin {
            pages.hidden.clear();
            pages.path = self.path.into();
            pages.vault = Arc::downgrade(&s.v);
            pages.text = Some(state.text().clone());
        }
        pages.writer = Some(snapshot.source.clone());
        pages.watch = self.linked.map(|_| {
            (
                cx.weak_entity(),
                state.visible_row_range(),
                state
                    .selections()
                    .into_iter()
                    .map(|(r, _)| lines(state.text(), r))
                    .collect(),
            )
        });
        let mut next = Vec::new();
        for (row, r, link) in &snapshot.media.pdfs {
            let previous = slots
                .binary_search_by_key(&r.start, |p| p.marker)
                .ok()
                .map(|i| &slots[i])
                .filter(|slot| {
                    same_origin
                        && slot.link == *link
                        && slot.parent == parent
                        && ropes_are_instances(&slot.source, state.text())
                });
            if pages
                .watch
                .as_ref()
                .map(|(_, _, active)| active)
                .unwrap_or(&snapshot.active)
                .iter()
                .any(|a| a.start < r.end && r.start < a.end)
            {
                // Keep only the page number while the caret reveals the source.
                // Discard the slot so stale click handlers cannot navigate.
                if let Some(slot) = previous {
                    pages.hidden.insert(r.start, slot.page.get());
                }
                continue;
            }
            if let Some(slot) = previous {
                next.push(slot.clone());
            } else {
                next.push(Rc::new(Slot {
                    row: *row,
                    marker: r.start,
                    owner: cx.entity().downgrade(),
                    editor: self.e.entity_id(),
                    parent,
                    source: state.text().clone(),
                    link: link.clone(),
                    page: Cell::new(
                        pages
                            .hidden
                            .remove(&r.start)
                            .unwrap_or_else(|| link.as_ref().map_or(1, |t| t.page)),
                    ),
                }));
            }
        }
        let changed =
            slots.len() != next.len() || slots.iter().zip(&next).any(|(a, b)| !Rc::ptr_eq(a, b));
        if changed {
            *slots = next;
        }
        changed
    }

    pub(crate) fn pdf_queue(&self, cx: &App) -> crate::pdf::PreviewQueue {
        let slots = self.media.pdfs.borrow();
        if slots.is_empty() || self.reading {
            return Default::default();
        }
        let editor = self.e.read(cx);
        if !ropes_are_instances(editor.text(), &slots[0].source) {
            return Default::default();
        }
        let visible = editor.visible_row_range().unwrap_or(0..1);
        let first = slots.partition_point(|s| s.row < visible.start);
        let last = slots.partition_point(|s| s.row < visible.end).max(first);
        let mut pages = crate::pdf::PreviewQueue::default();
        for slot in slots[first..last]
            .iter()
            .chain(slots[last..].iter())
            .chain(slots[..first].iter().rev())
        {
            if editor.display_map().is_buffer_line_hidden(slot.row) {
                continue;
            }
            let Some(t) = slot.target() else {
                continue;
            };
            if pages.add(&t, visible.contains(&slot.row)) {
                break;
            }
        }
        pages
    }
}
