use super::*;
use vault::web::reader;

enum Response {
    Redirect(String),
    Document(reader::Document),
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
            reader::extract(url, &mime, &body).map(Response::Document)
        }
        code => Err(format!("HTTP {code}")),
    }
}

impl Page {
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
                    Ok(Response::Document(doc)) => break Ok(doc),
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
                    Ok(reader::Document {
                        title,
                        text,
                        links,
                        anchors,
                        truncated,
                    }) => {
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
                        p.text = Some(text);
                        p.loaded = true;
                        p.message.clear();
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

struct Visit {
    url: String,
    offset: Pixels,
}

#[derive(Default)]
pub(super) struct Navigation {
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
        if !self.text_only {
            return true;
        }
        if self.reader_pending {
            return false;
        }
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
        if self.reader_pending || !self.text_only || !self.loaded {
            return Err("Reader is not ready");
        }
        let link = self.nav.links.get(index).ok_or("Unknown link")?;
        if self.filter.borrow().blocks(&link.url) {
            self.blocked += 1;
            self.message = "Домен заблокирован в настройках".into();
            cx.notify();
            return Err("Blocked domain");
        }
        let url = link.url.clone();
        let current = self.visit();
        self.nav.forward.clear();
        if self.nav.back.len() >= 100 {
            self.nav.back.remove(0);
        }
        self.nav.back.push(current);
        self.navigate(url, None, cx);
        Ok(())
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
        to.push(current);
        self.navigate(next.url, Some(next.offset), cx);
    }

    fn navigate(&mut self, url: String, restore: Option<Pixels>, cx: &mut Context<Desk>) {
        let local = self.loaded && self.url.split('#').next() == url.split('#').next();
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
