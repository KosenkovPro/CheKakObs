use super::{Arc, Context, Desk, Duration, Page, Rc};

impl Page {
    pub(super) fn return_to_reader(&mut self, cx: &mut Context<Desk>) {
        self.capture_visual(None, cx);
    }

    pub(in crate::web) fn find_in_visual(
        &mut self,
        host: gpui::AnyWindowHandle,
        cx: &mut Context<Desk>,
    ) {
        self.capture_visual(Some(host), cx);
    }

    fn capture_visual(&mut self, find: Option<gpui::AnyWindowHandle>, cx: &mut Context<Desk>) {
        if self.visual.extracting {
            return;
        }
        let Some((rx, ticket)) = self
            .visual
            .surface
            .as_ref()
            .filter(|_| self.visual.ready)
            .and_then(|surface| surface.capture(find.is_some()))
            .or_else(|| {
                let worker = self.visual.worker.as_ref().filter(|_| self.visual.ready)?;
                worker
                    .commands
                    .send(if find.is_some() {
                        super::site_worker::FIND
                    } else {
                        super::site_worker::SELECT
                    })
                    .ok()?;
                Some(worker.selections.clone())
            })
            .zip(self.visual.ticket.as_ref().map(Arc::downgrade))
        else {
            self.visual.close();
            self.generation = self.generation.wrapping_add(1);
            self.require_reader_selection();
            if let Some(host) = find {
                self.focus_find_after_read(host, cx);
            }
            cx.notify();
            return;
        };
        let original_host = self.host;
        let generation = self.generation;
        let url = self.url.clone();
        let source = self.visual.source.clone();
        let executor = cx.background_executor().clone();
        self.visual.extracting = true;
        let life = Rc::downgrade(&self.life);
        let timeout = rx.downgrade();
        let delay = cx.background_executor().timer(Duration::from_secs(2));
        cx.spawn(async move |desk, cx| {
            let _timer = cx.background_executor().spawn(async move {
                delay.await;
                if let Some(rx) = timeout.upgrade() {
                    rx.close();
                }
            });
            let reply = rx.recv().await.ok();
            let oversized = reply.as_ref().is_some_and(|s| s.len() > super::site_worker::SELECTION_LIMIT || s.trim()=="[]");
            let capture = match (reply, source) {
                (Some(raw), Some(source)) if !oversized => Some(executor.spawn(async move {
                    crate::web::reader::Capture::webkit(&url, &raw, &source)
                }).await),
                _ => None,
            };
            let _ = desk.update(cx, |d, cx| {
                let Some(i) = d.web.locate(&life) else { return };
                let p = &mut d.web.items[i];
                if !p
                    .visual
                    .ticket
                    .as_ref()
                    .is_some_and(|owner| ticket.ptr_eq(&Arc::downgrade(owner)))
                {
                    return;
                }
                if p.generation != generation || (find.is_some() && p.host != original_host) {
                    p.visual.extracting = false;
                    cx.notify();
                    return;
                }
                if oversized && find.is_none() {
                    p.visual.extracting = false;
                    p.message =
                        "Страница или выделение слишком велики. Сократите выделение или снимите его.".into();
                    cx.notify();
                    return;
                }
                if capture.as_ref().is_some_and(|c| !c.valid_selection()) {
                    p.visual.extracting = false;
                    p.message = "Не удалось восстановить выделение".into();
                    cx.notify();
                    return;
                }
                // In fallback mode the GPUI reader remains usable alongside
                // the worker. An empty reply must not erase its own selection.
                let separate = p.visual.worker.is_some();
                p.visual.close();
                p.generation = p.generation.wrapping_add(1);
                match capture {
                    Some(c) if !c.document.text.is_empty() && find.is_none() && separate && c.selection.is_none() && p.selected().is_some() => {}
                    Some(c) if !c.document.text.trim().is_empty() => p.install_webkit_reader(c),
                    _ => p.require_reader_selection(),
                }
                if let Some(host) = find {
                    p.focus_find_after_read(host, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn require_reader_selection(&mut self) {
        self.selection_required = true;
        self.selection = Default::default();
        self.message =
            "Не удалось прочитать страницу WebKit. Выделите текст в читалке перед сохранением."
                .into();
    }

    fn install_webkit_reader(&mut self, capture: crate::web::reader::Capture) {
        self.message.clear();
        self.selection = Default::default();
        self.find = None;
        if capture.fragment_only {
            if let Some(text) = self.text.take() {
                let nav = self.nav.replace_content(Default::default());
                self.visual.full_reader = Some(Box::new((text, nav)));
            }
            self.message = "Открыт только выделенный фрагмент. Для чтения всей страницы снимите выделение в браузере.".into();
        } else if capture.document.truncated {
            self.message = "Страница сокращена. Список ссылок может быть неполным.".into();
        }
        self.install_capture(capture.document);
        if let Some(range) = capture.selection
            && self.select(range.start, range.end).is_ok()
        {
            let _ = self.reveal_selection(false);
        }
    }
}
