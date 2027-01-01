use super::*;
use vault::web::reader;

#[derive(Default)]
pub(super) struct Capture {
    pub selection: Option<std::ops::Range<usize>>,
    pub fragment_only: bool,
    pub too_long: bool,
    pub document: reader::Document,
}

impl Capture {
    // Refuse to replace a selected passage with the full document when
    // renderer offsets are stale or fall inside a UTF-8 character.
    pub(super) fn valid_selection(&self) -> bool {
        match &self.selection {
            Some(range) => !range.is_empty() && self.document.text.get(range.clone()).is_some(),
            None => !self.fragment_only,
        }
    }

    #[cfg(unix)]
    pub(super) fn webkit(url: &str, raw: &str, snapshot: &vault::web::snapshot::Snapshot) -> Self {
        let mut result = Self::parse(url, raw);
        // The offline DOM only contains same-page fragments and link
        // indices. Never accept an arbitrary destination from the renderer.
        let mut bytes = 0usize;
        result.document.links.retain_mut(|link| {
            if same_document(url, &link.url) && link.url.contains('#') {
                return true;
            }
            let Some(target) = link
                .url
                .strip_prefix(vault::web::snapshot::NAV)
                .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|s| s.parse().ok())
                .and_then(|i| snapshot.link(i))
            else {
                return false;
            };
            bytes += target.len();
            if bytes > 2_000_000 {
                return false;
            }
            link.url = target.to_owned();
            true
        });
        result.document.truncated |= bytes > 2_000_000;
        result
    }

    fn parse(url: &str, raw: &str) -> Self {
        type Reply = ((u8, bool, String), [String; 3]);
        let Ok(((kind, too_long, body), [selected, before, after])) =
            serde_json::from_str::<Reply>(raw)
        else {
            return Self::default();
        };
        let mime = match kind {
            0 => "text/html",
            2 => "text/plain",
            _ => return Self::default(),
        };
        let too_long = too_long || body.len() > 4 << 20;
        if !too_long && let Ok(mut document) = reader::extract(url, mime, body.as_bytes()) {
            document.truncated |= kind == 2;
            let selection = selection::reader_range(&document.text, &selected, &before, &after);
            if selected.is_empty() || selection.is_some() {
                return Self {
                    selection,
                    document,
                    ..Default::default()
                };
            }
        }
        // Never widen an intended selection into a full-page save if text
        // was truncated, did not match or occurred at ambiguous positions.
        if !selected.is_empty()
            && let Ok(document) = reader::extract(url, "text/plain", selected.trim().as_bytes())
        {
            return Self {
                selection: Some(0..document.text.len()),
                fragment_only: true,
                document,
                ..Default::default()
            };
        }
        Self {
            too_long,
            ..Default::default()
        }
    }
}

impl Page {
    #[cfg(windows)]
    pub(super) fn parse_capture(
        &self,
        generation: u64,
        raw: String,
        find: Option<FindRequest>,
        cx: &mut Context<Desk>,
    ) {
        let url = self.url.clone();
        let tx = self.tx.clone();
        let job = cx
            .background_executor()
            .spawn(async move { Capture::parse(&url, &raw) });
        cx.spawn(async move |_, _| {
            let _ = tx.send(Event::Text(generation, job.await, find));
        })
        .detach();
    }

    pub(super) fn install_capture(&mut self, document: reader::Document) {
        self.selection_required = false;
        self.text = (!document.text.trim().is_empty()).then_some(document.text);
        self.nav.links = Rc::new(document.links);
        self.nav.anchors = document.anchors;
        self.nav.truncated = document.truncated;
        let restore = self
            .nav
            .restore
            .take()
            .filter(|v| same_document(&v.url, &self.url));
        #[cfg(windows)]
        {
            self.nav.native_url = Some(self.url.clone());
        }
        let offset = restore.map(|v| {
            self.url = v.url;
            v.offset
        });
        self.nav.position(&self.url, offset);
    }
}

enum Response {
    Redirect(String),
    Document(
        reader::Document,
        Option<Arc<vault::web::snapshot::Snapshot>>,
    ),
}

fn request(url: &str) -> vault::Result<Response> {
    let agent = crate::updates::http_agent(url.starts_with("https://"));
    let mut response = agent
        .get(url)
        .header("User-Agent", "CheKakObs-Reader")
        .header("Accept", "text/html, text/plain")
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(|error| match error {
            ureq::Error::StatusCode(code) => format!("HTTP {code}"),
            _ => "Не удалось загрузить страницу".to_string(),
        })?;
    match response.status().as_u16() {
        301 | 302 | 303 | 307 | 308 => {
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or("Нет адреса перенаправления")?;
            Ok(Response::Redirect(reader::redirect(url, location)?))
        }
        200 => {
            let mime = response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .ok_or("Не указан формат страницы")?
                .to_owned();
            let body = response
                .body_mut()
                .with_config()
                .limit(4 << 20)
                .read_to_vec()
                .map_err(|_| "Не удалось прочитать страницу в пределах 4 МиБ")?;
            let (doc, decoded) = reader::extract_with_source(url, &mime, &body)?;
            let snapshot = if cfg!(unix)
                && mime
                    .split(';')
                    .next()
                    .is_some_and(|m| m.trim().eq_ignore_ascii_case("text/html"))
            {
                vault::web::snapshot::Snapshot::parse(url, decoded.as_ref())
                    .ok()
                    .map(Arc::new)
            } else {
                None
            };
            Ok(Response::Document(doc, snapshot))
        }
        code => Err(format!("HTTP {code}")),
    }
}

impl Page {
    pub(super) fn can_retry_as_text(&self) -> bool {
        self.engine_failed
            && self.failed
            && !self.suspended
            && !self.text_only
            && self.browser.is_none()
            && self.video.is_none()
            && !self.reader_pending
    }

    pub(super) fn can_toggle_reader(&self) -> bool {
        if self.reader_pending {
            return false;
        }
        #[cfg(unix)]
        if self.text_only {
            return self.loaded && self.visual.source.is_some();
        }
        !self.text_only || self.loaded
    }
    pub(super) fn showing_reader(&self) -> bool {
        #[cfg(unix)]
        if self.text_only {
            return !self.visual.active();
        }
        self.text.is_some()
    }
    pub(super) fn load_text(&mut self, cx: &mut Context<Desk>) {
        let restore = self.loaded.then(|| self.nav.scroll.offset().y);
        self.fetch_text(restore, cx);
    }
    fn fetch_text(&mut self, restore: Option<Pixels>, cx: &mut Context<Desk>) {
        if self.reader_pending {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.reader_pending = true;
        #[cfg(unix)]
        self.visual.unload();
        self.failed = false;
        self.loaded = false;
        self.find = None;
        self.text = None;
        self.selection = Default::default();
        self.nav.focus = None;
        self.nav.links = Rc::default();
        self.nav.anchors.clear();
        self.nav.truncated = false;
        self.blocked = 0;
        self.message = "Загрузка текста…".into();
        let mut url = self.url.clone();
        let life = Rc::downgrade(&self.life);
        let filter = self.filter.clone();
        cx.spawn(async move |desk, cx| {
            let mut redirects = 0;
            let result = loop {
                if life.upgrade().is_none() {
                    return;
                }
                if filter.borrow().blocks(&url) {
                    break Err("Домен заблокирован в настройках".into());
                }
                let address = url.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { request(&address) })
                    .await;
                if filter.borrow().blocks(&url) {
                    break Err("Домен заблокирован в настройках".into());
                }
                match result {
                    Ok(Response::Redirect(next)) if redirects < 5 => {
                        url = next;
                        redirects += 1;
                    }
                    Ok(Response::Redirect(_)) => break Err("Слишком много перенаправлений".into()),
                    Ok(Response::Document(doc, snapshot)) => break Ok((doc, snapshot)),
                    Err(error) => break Err(error),
                }
            };
            let _ = desk.update(cx, |d, cx| {
                let Some(i) = d.web.locate(&life) else { return };
                let p = &mut d.web.items[i];
                if p.generation != generation {
                    return;
                }
                p.reader_pending = false;
                match result {
                    Ok((
                        reader::Document {
                            title,
                            text,
                            links,
                            anchors,
                            truncated,
                        },
                        _snapshot,
                    )) => {
                        p.nav.links = Rc::new(links);
                        p.nav.anchors = anchors;
                        p.nav.truncated = truncated;
                        p.nav.position(&url, restore);
                        p.title = if title.is_empty() {
                            url.chars().take(100).collect()
                        } else {
                            title
                        };
                        if p.url != url {
                            p.remembered = None;
                        }
                        p.url = url;
                        p.selection_required = false;
                        p.text = Some(text);
                        p.loaded = true;
                        p.message.clear();
                        #[cfg(unix)]
                        p.visual_loaded(_snapshot, cx);
                    }
                    Err(error) => {
                        p.blocked = usize::from(filter.borrow().blocks(&url));
                        p.failed = true;
                        p.message = error;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn same_document(a: &str, b: &str) -> bool {
    a.split('#').next() == b.split('#').next()
}

struct Visit {
    url: String,
    offset: Pixels,
}

#[derive(Default)]
pub(super) struct Navigation {
    #[cfg(windows)]
    native_url: Option<String>,
    restore: Option<Visit>,
    back: Vec<Visit>,
    forward: Vec<Visit>,
    pub(super) links: Rc<Vec<reader::Link>>,
    pub(super) truncated: bool,
    anchors: std::collections::HashMap<String, usize>,
    pub(super) scroll: ScrollHandle,
    pub(super) pending: std::cell::Cell<Option<usize>>,
    pub(super) focus: Option<usize>,
}
impl Navigation {
    // Switching to a fragment only changes the visible document. History
    // stays with the tab, including any visits made while viewing the clip.
    #[cfg(unix)]
    pub(super) fn replace_content(&mut self, mut next: Self) -> Self {
        next.back = std::mem::take(&mut self.back);
        next.forward = std::mem::take(&mut self.forward);
        next.restore = self.restore.take();
        std::mem::replace(self, next)
    }

    pub(super) fn reset_document(&mut self) {
        *self = Self {
            back: std::mem::take(&mut self.back),
            forward: std::mem::take(&mut self.forward),
            restore: self.restore.take(),
            ..Default::default()
        };
    }

    #[cfg(windows)]
    pub(super) fn native_anchor_changed(&self, url: &str) -> bool {
        self.native_url
            .as_deref()
            .is_some_and(|original| original != url && same_document(original, url))
    }

    fn position(&mut self, url: &str, restore: Option<Pixels>) {
        self.focus = None;
        self.scroll = ScrollHandle::new();
        self.scroll
            .set_offset(point(px(0.), restore.unwrap_or_default()));
        self.pending.set(if restore.is_some() {
            None
        } else {
            reader::anchor(url, &self.anchors)
        });
    }
}
impl Page {
    pub(super) fn can_move(&self, op: Op) -> bool {
        if self.reader_pending {
            return false;
        }
        #[cfg(windows)]
        if !self.text_only {
            let next = match op {
                Op::Back => self.nav.back.last(),
                Op::Forward => self.nav.forward.last(),
                _ => return false,
            };
            return (self.reader_visible()
                && next.is_some_and(|visit| same_document(&self.url, &visit.url)))
                || self
                    .browser
                    .as_ref()
                    .is_some_and(|browser| browser.can_move(op));
        }
        self.has_reader_history(op)
    }
    pub(super) fn has_reader_history(&self, op: Op) -> bool {
        match op {
            Op::Back => !self.nav.back.is_empty(),
            Op::Forward => !self.nav.forward.is_empty(),
            _ => false,
        }
    }

    pub(super) fn follow(
        &mut self,
        index: usize,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        if self.reader_pending || !self.reader_visible() || !self.loaded {
            return Err("Reader is not ready");
        }
        let link = self.nav.links.get(index).ok_or("Unknown link")?;
        self.follow_address(link.url.clone(), cx)
    }

    pub(super) fn follow_address(
        &mut self,
        url: String,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        if self.reader_pending || (!self.text_only && !self.reader_visible()) || !self.loaded {
            return Err("Reader is not ready");
        }
        if self.filter.borrow().blocks(&url) {
            self.blocked += 1;
            self.message = "Домен заблокирован в настройках".into();
            cx.notify();
            return Err("Blocked domain");
        }
        #[cfg(windows)]
        if !self.text_only && !same_document(&self.url, &url) {
            let browser = self.browser.as_ref().ok_or("Browser unavailable")?;
            browser
                .navigate_reader(&url)
                .map_err(|_| "Could not navigate to link")?;
            self.reader_pending = true;
        }
        let current = self.visit();
        self.nav.forward.clear();
        if self.nav.back.len() >= 100 {
            self.nav.back.remove(0);
        }
        self.nav.back.push(current);
        if self.reader_pending {
            cx.notify();
        } else {
            self.navigate(url, None, cx);
        }
        Ok(())
    }

    pub(super) fn reader_destination(&self, url: &str) -> (bool, Option<usize>) {
        if !same_document(&self.url, url) {
            return (false, None);
        }
        (true, reader::anchor(url, &self.nav.anchors))
    }

    #[cfg(windows)]
    pub(super) fn remember_reader_reload(&mut self) {
        self.nav.restore = Some(self.visit());
        self.reader_pending = true;
    }

    fn visit(&self) -> Visit {
        Visit {
            url: self.url.clone(),
            offset: if self.loaded {
                self.nav.scroll.offset().y
            } else {
                px(0.)
            },
        }
    }

    pub(super) fn history(&mut self, op: Op, cx: &mut Context<Desk>) {
        if !self.can_move(op) {
            return;
        }
        let current = self.visit();
        let (from, to) = if matches!(op, Op::Back) {
            (&mut self.nav.back, &mut self.nav.forward)
        } else {
            (&mut self.nav.forward, &mut self.nav.back)
        };
        let Some(next) = from.pop() else { return };
        if self.filter.borrow().blocks(&next.url) {
            from.push(next);
            self.message = "Домен заблокирован в настройках".into();
            self.blocked += 1;
            cx.notify();
            return;
        }
        #[cfg(windows)]
        if !self.text_only && !same_document(&self.url, &next.url) {
            let Some(view) = &self.browser else {
                from.push(next);
                return;
            };
            if let Err(error) = view.run(op, self.tx.clone(), self.generation, None) {
                from.push(next);
                self.message = error.to_string();
            } else {
                to.push(current);
                self.nav.restore = Some(next);
                self.reader_pending = true;
            }
            cx.notify();
            return;
        }
        to.push(current);
        self.navigate(next.url, Some(next.offset), cx);
    }

    fn navigate(&mut self, url: String, restore: Option<Pixels>, cx: &mut Context<Desk>) {
        let local = self.loaded && same_document(&self.url, &url);
        self.selection = Default::default();
        if self.url != url {
            self.remembered = None;
        }
        self.url = url;
        if local {
            self.generation = self.generation.wrapping_add(1);
            self.message.clear();
            self.nav.position(&self.url, restore);
        } else {
            self.title = self.url.chars().take(100).collect();
            self.fetch_text(restore, cx);
        }
        cx.notify();
    }

    pub(super) fn reveal_selection(&self, end: bool) -> Result<(), &'static str> {
        let range = self.selected().ok_or("Select reader text first")?;
        let byte = if end {
            let text = self.text.as_deref().ok_or("Open the reader first")?;
            text.floor_char_boundary(range.end - 1)
        } else {
            range.start
        };
        self.nav.pending.set(Some(byte));
        Ok(())
    }

    pub(super) fn reveal_link(&mut self, index: Option<usize>, cx: &mut Context<Desk>) {
        self.nav.focus = index;
        self.nav.pending.set(
            index
                .and_then(|i| self.nav.links.get(i))
                .map(|l| l.range.start),
        );
        cx.notify();
    }

    pub(crate) fn reader_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Desk>) -> bool {
        if self.video.is_some() {
            return e.keystroke.modifiers == Modifiers::default()
                && self.video_key(&e.keystroke.key, e.is_held);
        }
        #[cfg(unix)]
        if let Some(surface) = &self.visual.surface {
            return self.visual.ready && !self.visual.extracting && surface.key(e);
        }
        if !self.reader_visible() {
            return false;
        }
        let m = e.keystroke.modifiers;
        if self.selection_key(e, cx) {
            return true;
        }
        if self.text.is_none() || !self.loaded || m.alt || m.platform || m.control {
            return false;
        }
        let key = e.keystroke.key.as_str();
        let scroll = &self.nav.scroll;
        let y = scroll.offset().y;
        let step = (scroll.bounds().size.height - px(32.)).max(px(32.));
        let min = -scroll.max_offset().y;
        let n = self.nav.links.len();
        let next = match key {
            "tab" if n > 0 => {
                let index = match (self.nav.focus, m.shift) {
                    (None, false) => 0,
                    (None, true) => n - 1,
                    (Some(i), true) => (i + n - 1) % n,
                    (Some(i), false) => (i + 1) % n,
                };
                self.reveal_link(Some(index), cx);
                return true;
            }
            "escape" if self.nav.focus.is_some() => {
                self.reveal_link(None, cx);
                return true;
            }
            "enter" if self.nav.focus.is_some() => {
                if !e.is_held
                    && let Some(i) = self.nav.focus
                {
                    let _ = self.follow(i, cx);
                }
                return true;
            }
            "home" => px(0.),
            "end" => min,
            "up" => y + px(32.),
            "down" => y - px(32.),
            "pageup" => y + step,
            "space" if m.shift => y + step,
            "pagedown" | "space" => y - step,
            _ => return false,
        };
        scroll.set_offset(point(px(0.), next.clamp(min, px(0.))));
        cx.notify();
        true
    }

    pub(super) fn body(
        &self,
        text: &str,
        desk: WeakEntity<Desk>,
        accent: Rgba,
        focus: FocusHandle,
    ) -> AnyElement {
        let links = self.nav.links.clone();
        let style = HighlightStyle {
            color: Some(accent.into()),
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            }),
            ..Default::default()
        };
        let marks = links.iter().enumerate().map(|(i, l)| {
            let mut style = style;
            if self.nav.focus == Some(i) {
                style.background_color = Some(accent.opacity(0.24).into());
            }
            (l.range.clone(), style)
        });
        let selection = self.selected().map(|range| {
            (
                range,
                HighlightStyle {
                    background_color: Some(accent.opacity(0.40).into()),
                    ..Default::default()
                },
            )
        });
        let hits = self.find.iter().flat_map(|f| f.highlights());
        let styled = StyledText::new(text.to_owned()).with_highlights(combine_highlights(
            combine_highlights(marks, hits),
            selection,
        ));
        let layout = styled.layout().clone();
        let ranges = links.iter().map(|l| l.range.clone()).collect();
        // InteractiveText supplies cursor and tooltip hit testing. The parent
        // distinguishes a click from a selection drag before following a link.
        let label = InteractiveText::new(("reader-links", self.player_id), styled)
            .on_click(ranges, |_, _, _| {})
            .tooltip(move |byte, w, cx| {
                let i = links.partition_point(|l| l.range.end <= byte);
                let link = links.get(i).filter(|l| l.range.contains(&byte))?;
                Some(gpui_component::tooltip::Tooltip::new(link.url.clone()).build(w, cx))
            });
        let mut body = self.selectable_body(
            div().min_w_0().child(label),
            layout.clone(),
            desk.clone(),
            focus.clone(),
        );
        if let Some(at) = self.nav.pending.take() {
            let scroll = self.nav.scroll.clone();
            body = body.child(
                canvas(
                    |_, _, _| (),
                    move |_, _, w, _| {
                        if let Some(pos) = layout.position_for_index(at) {
                            let y = scroll.offset().y + scroll.bounds().top() - pos.y;
                            w.on_next_frame(move |w, _| {
                                scroll.set_offset(point(
                                    px(0.),
                                    y.clamp(-scroll.max_offset().y, px(0.)),
                                ));
                                w.refresh();
                            });
                        }
                    },
                )
                .absolute(),
            );
        }
        self.selection_menu(body, desk, focus)
    }
}

#[cfg(all(test, unix))]
mod webkit_capture_tests {
    use super::*;
    use vault::web::snapshot::Snapshot;

    #[test]
    fn resolves_only_snapshot_links_and_local_anchors() {
        let url = "https://example.org/page";
        let snapshot = Snapshot::parse(url, r#"<a href="/target">link</a>"#).unwrap();
        let html = r##"<h2 id="part">Заголовок</h2>
            <a href="https://ckobs.invalid/link/0">link</a>
            <a href="https://ckobs.invalid/link/99">invalid</a>
            <a href="https://example.net/direct">unexpected</a>
            <a href="#part">local</a>"##;
        let raw = serde_json::json!([[0, false, html], ["Заголовок", "", ""]]).to_string();
        let c = Capture::webkit(url, &raw, &snapshot);
        assert_eq!(&c.document.text[c.selection.unwrap()], "Заголовок");
        let urls: Vec<_> = c.document.links.iter().map(|l| l.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://example.org/target",
                "https://example.org/page#part"
            ]
        );
    }

    #[test]
    fn selected_fragment_survives_document_overflow() {
        let url = "https://example.org/page";
        let snapshot = Snapshot::parse(url, "<p>text</p>").unwrap();
        let raw = serde_json::json!([[0, true, ""], ["текст 🐈", "", ""]]).to_string();
        let c = Capture::webkit(url, &raw, &snapshot);
        assert!(c.fragment_only);
        assert_eq!(&c.document.text[c.selection.unwrap()], "текст 🐈");
        assert!(c.document.links.is_empty());
    }
}

#[cfg(test)]
mod capture_selection_tests {
    use super::*;

    #[test]
    fn fragment_requires_a_nonempty_utf8_range() {
        let mut capture = Capture {
            fragment_only: true,
            document: reader::Document {
                text: "🌊Я".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(!capture.valid_selection());
        for range in [0..0, 0..1, 1..4, 4..7] {
            capture.selection = Some(range);
            assert!(!capture.valid_selection());
        }
        capture.selection = Some(4..6);
        assert!(capture.valid_selection());
        capture.selection = None;
        capture.fragment_only = false;
        assert!(capture.valid_selection());
    }
}
