use super::*;

impl Popout {
    pub(super) fn start_show(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let h = w.window_handle();
        self.clear_preview(w, cx);
        let result = self.desk.update(cx, |d, cx| -> vault::Result<()> {
            let tab = d.window_tab(h).ok_or("Заметка уже закрыта")?;
            let show = slides::Show::from_tab(tab, &d.v, cx)?;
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
        target: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = w.window_handle().window_id();
        let _ = self.desk.update(cx, |d, cx| {
            let Some(show) = d.window_slides.get_mut(&id) else {
                return;
            };
            cx.notify();
            if let Some(i) = target {
                match show.seek(&d.v, i) {
                    Ok(()) => return,
                    Err(message) => d.status = message,
                }
            }
            d.window_slides.remove(&id);
        });
        cx.notify();
    }
}
