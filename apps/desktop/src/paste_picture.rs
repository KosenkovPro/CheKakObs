use super::*;

impl Desk {
    pub(super) fn paste_picture(&mut self, bytes: Vec<u8>, w: &mut Window, cx: &mut Context<Self>) {
        let t = &self.tabs[self.active];
        let editor = t.e.clone();
        let e = editor.read(cx);
        if t.conflict.is_some() || t.popout.is_some() || !e.is_editable() {
            self.status = "Вставка изображения сейчас недоступна".into();
            cx.notify();
            return;
        }
        let selections = e.selections();
        let range = selections[0].0.clone();
        let text = e.value();
        let path = t.n.path.clone();
        let rev = t.n.rev.clone();
        let format = self.workspace.links;
        let v = self.v.clone();
        let window = w.window_handle();
        self.status = "Подготовка изображения…".into();
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let copy = v.prepare_picture(&path, &rev, &text, range, bytes);
            (copy, path, rev, text)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (copy, path, rev, text) = job.await;
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |s, cx| {
                    let valid = s.tabs.get(s.active).is_some_and(|t| {
                        if t.e != editor
                            || t.n.path != path
                            || t.n.rev != rev
                            || t.conflict.is_some()
                            || t.popout.is_some()
                        {
                            return false;
                        }
                        let e = editor.read(cx);
                        e.is_editable()
                            && e.focus_handle(cx).is_focused(w)
                            && !e.is_composing()
                            && e.selections() == selections
                            && e.value() == text
                    });
                    if !valid
                        || s.preview()
                        || s.special_view()
                        || s.graph.is_some()
                        || s.review.is_some()
                    {
                        s.status = "Место вставки изменилось · изображение не вставлено".into();
                    } else {
                        match copy.and_then(|p| Arc::make_mut(&mut s.v).commit_picture(p, format)) {
                            Ok((name, link)) => {
                                editor.update(cx, |e, cx| e.replace(link, w, cx));
                                s.preview_draft(&editor, cx);
                                s.status = format!("{name} · Ctrl+Z отменяет вставку ссылки");
                                s.checkpoint(cx);
                                s.refresh(cx);
                            }
                            Err(message) => s.status = message,
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
}
