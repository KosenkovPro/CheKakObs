//! Live Preview PDF state belongs to one editor and one Markdown occurrence.
//! Paging changes the preview only. The source link retains its original page.
use super::*;
use std::cell::Cell;
use vault::PdfTarget;

pub(crate) struct Slot {
    pub(crate) row: usize,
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
        s.workspace.live
            && s.pdf_editors().any(|v| {
                if v.reading || v.e.entity_id() != self.editor {
                    return false;
                }
                let state = v.e.read(cx);
                if state.is_composing() || !ropes_are_instances(state.text(), &self.source) {
                    return false;
                }
                let slots = v.live.1.pdfs.borrow();
                slots
                    .binary_search_by_key(&self.row, |p| p.row)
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
                            .id(("pdf-error", self.row))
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
                        self.row,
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
    e: &'a Entity<EditorState>,
    reading: bool,
}
impl Desk {
    pub(crate) fn pdf_editors(&self) -> impl Iterator<Item = PdfEditor<'_>> {
        self.media_views().map(|(_, v)| PdfEditor {
            path: v.path,
            live: v.live,
            e: v.e,
            reading: v.reading,
        })
    }

    pub(crate) fn sync_pdf_editors(&self, parent: AnyWindowHandle, cx: &mut Context<Self>) {
        for editor in self.pdf_editors() {
            if editor.sync_pdf_slots(self, parent, cx) {
                editor.e.update(cx, |e, cx| e.refresh_spacers(cx));
            }
        }
    }
}
impl Tab {
    pub(crate) fn live_pdf_slots(&self) -> Vec<Rc<Slot>> {
        self.surface().live.1.pdfs.borrow().clone()
    }
}
impl PdfEditor<'_> {
    pub(super) fn sync_pdf_slots(
        &self,
        s: &Desk,
        parent: AnyWindowHandle,
        cx: &Context<Desk>,
    ) -> bool {
        let mut slots = self.live.1.pdfs.borrow_mut();
        let state = self.e.read(cx);
        let mut cache = self.live.0.borrow_mut();
        let Some(snapshot) = cache.as_mut().filter(|p| {
            s.workspace.live
                && !self.reading
                && !state.is_composing()
                && ropes_are_instances(&p.source, state.text())
        }) else {
            let changed = !slots.is_empty();
            slots.clear();
            return changed;
        };
        snapshot.media.resolve(&s.v, self.path, &snapshot.tables);
        if slots.is_empty() && snapshot.media.pdfs.is_empty() {
            return false;
        }
        let mut next = Vec::new();
        for (row, r, link) in &snapshot.media.pdfs {
            let previous = slots
                .binary_search_by_key(row, |p| p.row)
                .ok()
                .map(|i| &slots[i])
                .filter(|slot| {
                    slot.link == *link && ropes_are_instances(&slot.source, &snapshot.source)
                });
            if snapshot
                .active
                .iter()
                .any(|a| a.start < r.end && r.start < a.end)
            {
                // Keep only the page number while the caret reveals the source.
                // Discard the slot so stale click handlers cannot navigate.
                if let Some(slot) = previous {
                    snapshot.media.hidden_pages.insert(*row, slot.page.get());
                }
                continue;
            }
            if let Some(slot) = previous {
                next.push(slot.clone());
            } else {
                next.push(Rc::new(Slot {
                    row: *row,
                    owner: cx.entity().downgrade(),
                    editor: self.e.entity_id(),
                    parent,
                    source: snapshot.source.clone(),
                    link: link.clone(),
                    page: Cell::new(
                        snapshot
                            .media
                            .hidden_pages
                            .remove(row)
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
        let slots = self.live.1.pdfs.borrow();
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
