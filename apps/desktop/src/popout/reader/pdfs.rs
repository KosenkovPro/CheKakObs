use super::*;
use vault::PdfTarget;

impl Reader {
    pub(in crate::popout) fn pdf_queue(&self) -> pdf::PreviewQueue {
        if self.pdf_indices.is_empty() {
            return Default::default();
        }
        pdf::PreviewQueue::reader_pages(
            &self.rows,
            &self.scroll,
            &self.pdf_pages,
            Some(&self.pdf_indices),
        )
    }

    // Only the displayed page is mutable. Keep the parsed target intact,
    // including the original page for a selection, region or annotation.
    pub(super) fn retain_pdf_pages(&mut self, rows: &[vault::ReadingLine], indices: Vec<usize>) {
        let old = std::mem::replace(&mut self.pdf_indices, indices);
        if self.pdf_pages.is_empty() {
            return;
        }
        let previous = std::mem::take(&mut self.pdf_pages);
        if old.len() != self.pdf_indices.len() {
            return;
        }
        for (before, after) in old.into_iter().zip(self.pdf_indices.iter().copied()) {
            let Some(position) = previous.get(&before) else {
                continue;
            };
            let a = &self.rows[before];
            let b = &rows[after];
            if a.pdf == b.pdf
                && a.depth == b.depth
                && a.origin.as_ref().map(|o| &o.path) == b.origin.as_ref().map(|o| &o.path)
            {
                self.pdf_pages.insert(after, position.clone());
            }
        }
    }
}

use crate::pdf::CardAction as Action;

#[derive(Clone)]
struct Card {
    editor: EntityId,
    index: usize,
    generation: std::sync::Weak<vault::ReadingSources>,
    target: PdfTarget,
}

impl Popout {
    pub(super) fn reader_pdf(
        &self,
        d: &Desk,
        id: EntityId,
        i: usize,
        target: &PdfTarget,
        cx: &Context<Self>,
    ) -> AnyElement {
        let card = Card {
            editor: id,
            index: i,
            target: target.clone(),
            generation: Arc::downgrade(&self.readers[&id].sources),
        };
        let reset = self.readers[&id].pdf_pages.contains_key(&i);
        let items = Action::menu(
            d.appearance.language,
            target.page,
            d.pdf.page_count(target),
            reset,
        );
        let buttons = card.clone();
        let owner = cx.weak_entity();
        d.pdf_card_for(target, i, cx, move |p, _, step, w, cx| {
            p.pdf_action(&buttons, Action::Step(step), w, cx);
        })
        .id(("window-pdf-menu", i))
        .context_menu(move |mut menu, _, _| {
            for &(label, action) in &items {
                let owner = owner.clone();
                let card = card.clone();
                menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                    let _ = owner.update(cx, |p, cx| p.pdf_action(&card, action, w, cx));
                }));
            }
            menu
        })
        .into_any_element()
    }

    pub(in crate::popout) fn run_reader_pdf(
        &mut self,
        id: EntityId,
        index: usize,
        target: PdfTarget,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = self.readers.get(&id) else {
            return;
        };
        let card = Card {
            editor: id,
            index,
            generation: Arc::downgrade(&r.sources),
            target,
        };
        self.pdf_action(&card, action, w, cx);
    }

    fn pdf_action(&mut self, card: &Card, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        let id = card.editor;
        let i = card.index;
        let generation = &card.generation;
        let t = &card.target;
        let p = self;
        let h = w.window_handle();
        let Some(r) = p.readers.get_mut(&id) else {
            return;
        };
        if p.id != Some(id)
            || p.blank.active.is_some()
            || !generation.ptr_eq(&Arc::downgrade(&r.sources))
            || r.loading
            || r.error.is_some()
        {
            return;
        }
        let Some(original) = r.rows.get(i).and_then(|line| line.pdf.as_ref()) else {
            return;
        };
        if r.pdf_pages.get(&i).unwrap_or(original) != t {
            return;
        }
        let step = match action {
            Action::Step(step) => step,
            _ => 0,
        };
        let page = t.page.saturating_add_signed(step).max(1);
        let Ok(result) = p
            .desk
            .read_with(cx, |d, _| -> vault::Result<Option<String>> {
                if !d
                    .window_tab(h)
                    .is_some_and(|tab| tab.e.entity_id() == id && tab.n.path == r.path)
                    || d.v.local_media(&t.path) != Some(vault::LocalMedia::Pdf)
                {
                    return Err("PDF больше недоступен".into());
                }
                if step > 0 && !d.pdf.page_count(t).is_some_and(|n| page <= n) {
                    return Err("Проверьте номер страницы PDF".into());
                }
                if matches!(action, Action::Link | Action::Embed) {
                    let link = d.v.new_link(
                        &r.path,
                        &t.path,
                        &format!("#page={page}"),
                        None,
                        d.workspace.links,
                    )?;
                    return Ok(Some(if matches!(action, Action::Embed) {
                        format!("!{link}")
                    } else {
                        link
                    }));
                }
                Ok(None)
            })
        else {
            return;
        };
        match result {
            Err(message) => p.format_error = Some(message),
            Ok(Some(link)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(link));
                p.format_error = Some(format!("Ссылка на страницу {page} скопирована"));
            }
            Ok(None) => {
                p.format_error = None;
                match action {
                    Action::Step(0) => {
                        let _ = p.owner.update(cx, |_, main, cx| {
                            let _ = p.desk.update(cx, |desk, cx| {
                                main.activate_window();
                                desk.open_pdf(t.clone(), main, cx);
                            });
                        });
                    }
                    Action::Step(_) if page != original.page => {
                        r.pdf_pages
                            .entry(i)
                            .or_insert_with(|| original.clone())
                            .page = page;
                    }
                    _ => {
                        r.pdf_pages.remove(&i);
                    }
                }
            }
        }
        cx.notify();
    }
}
