use super::*;

impl Popout {
    pub(super) fn presentation_ready(&self, cx: &App) -> bool {
        self.field_sheet.is_none()
            && self.palette.is_none()
            && self.link_choice.is_none()
            && self.picture.is_none()
            && !self.blank.input.read(cx).is_composing()
            && !self.search.input.read(cx).is_composing()
            && !cx.has_active_drag()
    }

    pub(super) fn start_show(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        self.clear_preview(w, cx);
        let result = self.desk.update(cx, |d, cx| -> vault::Result<()> {
            let tab = d.window_tab(h).ok_or("Заметка уже закрыта")?;
            let show = slides::Show::from_tab(tab, d, cx)?;
            d.close_window_video(h);
            d.pdf.windows.remove(&h.window_id());
            d.window_slides.insert(h.window_id(), show);
            cx.notify();
            Ok(())
        });
        match result {
            Ok(Ok(())) => {
                self.format_error = None;
                self.slide_focus.focus(w, cx);
            }
            Ok(Err(message)) => self.format_error = Some(message),
            Err(_) => return,
        }
        cx.notify();
    }
    pub(super) fn step_show(
        &mut self,
        target: slides::Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = w.window_handle().window_id();
        let _ = self.desk.update(cx, |d, cx| {
            let Some(show) = d.window_slides.get_mut(&id) else {
                return;
            };
            cx.notify();
            if !matches!(target, slides::Action::Close) {
                match show.apply(&d.v, target) {
                    Ok(()) => return,
                    Err(message) => d.status = message,
                }
            }
            d.window_slides.remove(&id);
        });
        cx.notify();
    }
}
