use super::*;
use std::{rc::Rc, sync::mpsc};
mod attachments;
mod detached;
mod session;
pub(crate) use session::{PagePlan, RestorePage, playback_caption};
mod controls;
mod find;
mod inline;
#[cfg(windows)]
mod keyboard;
mod mcp;
pub(super) mod messages;
mod page_agent;
mod portable;
#[cfg(target_os = "macos")]
pub(crate) use portable::av_reader;
#[cfg(windows)]
pub(crate) use portable::mf_thumbnail;
pub(crate) use portable::thumbnail;
mod reader;
mod selection;
#[cfg(windows)]
mod site;
#[cfg(not(windows))]
mod site_portable;
#[cfg(unix)]
mod visual;
#[cfg(not(windows))]
pub(super) use site_portable::Preview;
#[cfg(not(windows))]
pub(super) mod site_worker;
#[cfg(windows)]
pub(super) use site::Preview;
#[cfg(windows)]
mod native;
pub(super) use inline::{Anchor, WindowAnchor};
#[cfg(windows)]
mod video;
#[cfg(windows)]
use native::Browser;
#[cfg(not(windows))]
struct Browser;

thread_local! {
    static WEB_ZOOM: std::cell::Cell<u16> = const { std::cell::Cell::new(100) };
    #[cfg(unix)]
    static WORKERS: std::cell::RefCell<Vec<std::rc::Weak<mpsc::Sender<u8>>>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) fn set_zoom(percent: u16) {
    if !(80..=150).contains(&percent) {
        return;
    }
    let previous = WEB_ZOOM.replace(percent);
    #[cfg(not(unix))]
    let _ = previous;
    #[cfg(unix)]
    if previous == percent {
        return;
    }
    #[cfg(unix)]
    WORKERS.with(|list| {
        list.borrow_mut().retain(|entry| {
            entry
                .upgrade()
                .is_some_and(|sender| sender.send(site_worker::zoom_command(percent)).is_ok())
        })
    });
}

#[cfg(unix)]
fn worker_commands() -> (Rc<mpsc::Sender<u8>>, mpsc::Receiver<u8>) {
    let (tx, rx) = mpsc::channel();
    let tx = Rc::new(tx);
    WORKERS.with(|list| {
        let mut list = list.borrow_mut();
        list.retain(|entry| entry.strong_count() != 0);
        list.push(Rc::downgrade(&tx));
    });
    let _ = tx.send(site_worker::zoom_command(WEB_ZOOM.get()));
    (tx, rx)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ReaderTarget {
    id: u64,
    generation: u64,
    selection: Option<(usize, usize)>,
}

#[derive(Clone, Copy)]
pub(super) enum Op {
    Back,
    Forward,
    Reload,
    Reader,
    Find,
    External,
    Save(ReaderTarget),
    Clip(ReaderTarget),
    Close,
    Dock,
    Fullscreen,
    Pin,
}
#[derive(Clone, Copy)]
struct FindRequest {
    window: AnyWindowHandle,
    detached: bool,
    lang: vault::UiLanguage,
}

#[cfg_attr(not(windows), allow(dead_code))]
enum Event {
    Ready(Browser),
    VideoReady,
    Blocked,
    Loading,
    Loaded(String, String),
    Failed(String),
    EngineFailed(String),
    #[cfg(windows)]
    Markup(u64, String, Option<FindRequest>),
    Text(u64, reader::Capture, Option<FindRequest>),
}
#[derive(Default)]
pub(super) struct Tabs {
    pub items: Vec<Page>,
    pub active: Option<usize>,
    inline: Option<inline::Player>,
    windows: std::collections::HashMap<WindowId, inline::Player<WindowAnchor>>,
    #[cfg(windows)]
    shortcuts: keyboard::Bindings,
    previous_peers: Vec<std::rc::Weak<()>>,
}
impl Tabs {
    // Window hosts, parked groups and pending callbacks track the page by identity.
    // Only the active tab is addressed by index.
    pub(super) fn move_page(&mut self, from: usize, to: usize) {
        if from == to {
            return;
        }
        let active = self.active.and_then(|i| self.key(i));
        let page = self.items.remove(from);
        self.items.insert(to, page);
        self.active = active.and_then(|key| self.locate(&key));
    }

    pub(super) fn key(&self, index: usize) -> Option<std::rc::Weak<()>> {
        Some(Rc::downgrade(&self.items.get(index)?.life))
    }

    pub fn update_filter(&mut self, filter: vault::web::Filter) {
        for page in self.items.iter_mut().filter(|p| p.video.is_none()) {
            #[cfg(unix)]
            page.visual.close();
            page.filter.replace(filter.clone());
        }
    }
    pub fn leave(&mut self) {
        if let Some(i) = self.active.take()
            && let Some(p) = self.items.get(i)
        {
            p.hide()
        }
    }
}
type SharedFilter = Rc<std::cell::RefCell<vault::web::Filter>>;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LoadMode {
    Resume(vault::VideoPlayback, bool),
    Probe,
    Suspended,
    Reader,
    Page,
}

pub(super) struct Page {
    saved_playback: Option<vault::VideoPlayback>,
    remembered: Option<String>,
    pub(crate) suspended: bool,
    // The row, not its current role or its selected tab, owns this page.
    group: std::sync::Weak<()>,
    pub pinned: bool,
    filter: SharedFilter,
    pub url: String,
    /// Local media path. None only for network pages.
    pub video: Option<String>,
    audio_only: bool,
    probing: bool,
    #[cfg(windows)]
    transport: controls::Transport,
    player_id: u64,
    presented: std::cell::Cell<bool>,
    fullscreen: Rc<std::cell::Cell<bool>>,
    time: vault::MediaTime,
    pub title: String,
    pub message: String,
    pub text: Option<String>,
    pub loaded: bool,
    pub blocked: usize,
    generation: u64,
    reader_pending: bool,
    selection_required: bool,
    #[cfg(windows)]
    resume_reader: bool,
    text_only: bool,
    #[cfg(unix)]
    visual: visual::Visual,
    nav: reader::Navigation,
    selection: selection::Selection,
    find: Option<find::Find>,
    browser: Option<Rc<Browser>>,
    portable: Option<portable::Player>,
    events: mpsc::Receiver<Event>,
    #[cfg(windows)]
    tx: mpsc::Sender<Event>,
    life: Rc<()>,
    pub(super) host: Option<AnyWindowHandle>,
    #[cfg(windows)]
    shortcuts: Option<Rc<std::cell::Cell<Option<AnyWindowHandle>>>>,
    opening: bool,
    detach_when_ready: Option<(AnyWindowHandle, std::time::Instant)>,
    // Deferred until the user explicitly loads a remembered destination.
    window_placement: Option<vault::Placement>,
    failed: bool,
    engine_failed: bool,
}
fn page_shortcut(cmd: &Cmd) -> Option<Op> {
    match cmd {
        Cmd::Pin => Some(Op::Pin),
        Cmd::GoBack => Some(Op::Back),
        Cmd::GoForward => Some(Op::Forward),
        _ => None,
    }
}

impl Page {
    pub(super) fn reader_target(&self) -> ReaderTarget {
        ReaderTarget {
            id: self.player_id,
            generation: self.generation,
            selection: self.selected().map(|r| (r.start, r.end)),
        }
    }

    fn reader_visible(&self) -> bool {
        #[cfg(unix)]
        if self.visual.active() && (!self.visual.ready || self.visual.surface.is_some()) {
            return false;
        }
        self.text.is_some()
    }

    pub(super) fn closed(&self, place: reopen::Place) -> reopen::Closed {
        reopen::Closed::Page {
            state: self.session_state(1, true),
            suspended: self.suspended,
            remember: self.remembered(),
            place,
        }
    }
    #[cfg(all(test, windows))]
    pub fn visible(&self) -> bool {
        self.browser.as_ref().is_some_and(|b| b.visible())
    }
    fn hide(&self) {
        if self.host.is_some() {
            return;
        }
        self.presented.set(false);
        #[cfg(unix)]
        if let Some(surface) = &self.visual.surface {
            surface.hide();
        }
        if let Some(player) = &self.portable {
            player.pause()
        }
        #[cfg(windows)]
        if let Some(view) = &self.browser {
            if self.video.is_some() {
                view.pause_video();
            }
            view.place(None)
        }
    }
    fn poll(&mut self, v: &Arc<Vault>, cx: &mut Context<Desk>) -> bool {
        if let (Some(player), Some(path)) = (&mut self.portable, &self.video) {
            let changed = player.poll(v, path, self.time, cx);
            player.wake_if_pending();
            return changed;
        }
        let mut dirty = false;
        while let Ok(event) = self.events.try_recv() {
            dirty = true;
            let engine_failed = matches!(&event, Event::EngineFailed(_));
            match event {
                Event::Ready(browser) => {
                    self.engine_failed = false;
                    self.browser = Some(Rc::new(browser));
                }
                Event::VideoReady => self.message.clear(),
                Event::Blocked => self.blocked += 1,
                Event::Loading => {
                    #[cfg(windows)]
                    {
                        self.resume_reader |= self.text.is_some();
                    }
                    self.nav.reset_document();
                    self.failed = false;
                    self.find = None;
                    self.selection = Default::default();
                    #[cfg(windows)]
                    {
                        self.reader_pending = self.resume_reader;
                    }
                    #[cfg(not(windows))]
                    {
                        self.reader_pending = false;
                    }
                    self.blocked = 0;
                    self.loaded = false;
                    self.generation = self.generation.wrapping_add(1);
                    self.text = None;
                    self.message = "Загрузка…".into();
                }
                Event::Loaded(url, title) => {
                    self.failed = false;
                    self.loaded = true;
                    if self.url != url {
                        self.remembered = None;
                    }
                    self.url = url;
                    self.title = title
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(100)
                        .collect();
                    self.message.clear();
                    #[cfg(windows)]
                    if std::mem::take(&mut self.resume_reader) {
                        self.reader_pending = false;
                        if let Some(view) = &self.browser {
                            match view.run(Op::Reader, self.tx.clone(), self.generation, None) {
                                Ok(()) => self.reader_pending = true,
                                Err(error) => self.message = error.to_string(),
                            }
                        }
                    }
                }
                Event::Failed(s) | Event::EngineFailed(s) => {
                    self.engine_failed = engine_failed;
                    #[cfg(windows)]
                    {
                        self.resume_reader = false;
                    }
                    self.nav = Default::default();
                    self.find = None;
                    self.selection = Default::default();
                    self.reader_pending = false;
                    self.failed = true;
                    self.loaded = false;
                    self.message = s;
                    self.text = None;
                }
                #[cfg(windows)]
                Event::Markup(g, raw, find_host) if g == self.generation && self.loaded => {
                    self.parse_capture(g, raw, find_host, cx);
                }
                Event::Text(g, text, find_host)
                    if g == self.generation && self.loaded && self.reader_pending =>
                {
                    self.reader_pending = false;
                    if find_host.is_some_and(|request| {
                        self.host != request.detached.then_some(request.window)
                    }) {
                        self.message.clear();
                        continue;
                    }
                    if !text.valid_selection() {
                        self.message = "Не удалось восстановить выделение".into();
                        continue;
                    }
                    self.find = None;
                    self.selection = Default::default();
                    self.nav.reset_document();
                    self.generation = self.generation.wrapping_add(1);
                    let reader::Capture {
                        selection,
                        fragment_only,
                        too_long,
                        document,
                    } = text;
                    self.install_capture(document);
                    if let Some(range) = selection {
                        if self.select(range.start, range.end).is_err() {
                            self.text = None;
                            self.nav.reset_document();
                            self.message = "Не удалось восстановить выделение".into();
                            continue;
                        }
                        let _ = self.reveal_selection(false);
                    }
                    self.message = if let Some(request) = find_host {
                        if too_long {
                            request
                                .lang
                                .text(
                                    "Страница слишком велика для поиска",
                                    "Page too large to search",
                                )
                                .into()
                        } else if self.text.is_none() {
                            request
                                .lang
                                .text("Нет текста для поиска", "No text to search")
                                .into()
                        } else {
                            String::new()
                        }
                    } else if too_long {
                        "Текст слишком большой. Выделите нужный фрагмент и откройте чтение снова."
                            .into()
                    } else if self.text.is_none() {
                        "Нет текста для чтения".into()
                    } else if fragment_only {
                        "Открыт только выделенный фрагмент. Для чтения всей страницы снимите выделение в браузере.".into()
                    } else {
                        String::new()
                    };
                    if let Some(request) = find_host
                        && self.text.is_some()
                    {
                        self.focus_find_after_read(request.window, cx);
                    }
                }
                _ => {}
            }
        }
        #[cfg(windows)]
        if self.video.is_some()
            && let Some(view) = &self.browser
        {
            dirty |= self.transport.poll(view, self.time);
        }
        dirty
    }
}
impl Desk {
    pub(super) fn page_owner(&self, i: usize) -> &Arc<()> {
        let owner = &self.web.items[i].group;
        if self.split.is_some() {
            for row in std::iter::once(&self.main_links[1])
                .chain(self.grid.branches.iter().map(|(_, p)| &p.branch_links))
            {
                if owner.ptr_eq(&Arc::downgrade(&row.group)) {
                    return &row.group;
                }
            }
        }
        &self.main_links[0].group
    }

    pub(super) fn group_pages(&self, row: &tabs::WindowRow) -> Vec<usize> {
        (0..self.web.items.len())
            .filter(|&i| Arc::ptr_eq(self.page_owner(i), &row.group))
            .collect()
    }

    // During restore_split the split can temporarily be taken out of Desk.
    // Resolve ownership directly rather than treating all pages as active.
    pub(super) fn resume_peer_page(&mut self) {
        let row = &self.main_links[1];
        if self.row_web(row).is_some() || self.row_graph(row).is_some() {
            return;
        }
        let group = Arc::downgrade(&row.group);
        if let Some(i) = self.web.items.iter().position(|p| p.group.ptr_eq(&group)) {
            self.main_links[1].web = self.web.key(i);
        }
    }

    pub(super) fn row_web(&self, row: &tabs::WindowRow) -> Option<usize> {
        self.web.locate(row.web.as_ref()?)
    }

    pub(super) fn peer_web(&self) -> Option<usize> {
        self.split.as_ref()?;
        self.row_web(&self.main_links[1])
    }

    pub(super) fn parked_pages(&self) -> impl Iterator<Item = usize> + '_ {
        // Peer renderers give a graph priority over the page in the same row.
        // Selection is retained when a different group is maximized.
        self.split
            .iter()
            .map(|_| &self.main_links[1])
            .chain(
                self.grid
                    .branches
                    .iter()
                    .map(|(_, pane)| &pane.branch_links),
            )
            .filter(|row| self.row_graph(row).is_none())
            .filter_map(|row| self.row_web(row))
    }

    pub(crate) fn displayed_pages(&self) -> impl Iterator<Item = usize> + '_ {
        self.web
            .active
            .into_iter()
            .chain(self.parked_pages().filter(|_| !self.group_zoomed()))
    }

    fn unpark_page(&mut self, i: usize) {
        let key = Rc::downgrade(&self.web.items[i].life);
        for row in std::iter::once(&mut self.main_links[1]).chain(
            self.grid
                .branches
                .iter_mut()
                .map(|(_, p)| &mut p.branch_links),
        ) {
            if row.web.as_ref().is_some_and(|k| k.ptr_eq(&key)) {
                row.web = None;
            }
        }
    }

    pub(super) fn current_web_key(&self) -> Option<std::rc::Weak<()>> {
        self.web.key(self.web.active?)
    }
    pub(crate) fn network_page_count(&self) -> (usize, usize) {
        self.web
            .items
            .iter()
            .filter(|p| p.video.is_none())
            .fold((0, 0), |(pages, windows), p| {
                let windows = windows + usize::from(p.host.is_some());
                #[cfg(unix)]
                let windows = windows + usize::from(p.visual.ready && p.visual.surface.is_none());
                (pages + 1, windows)
            })
    }

    pub(crate) fn network_page_stamp(&self) -> String {
        let pages = self
            .web
            .items
            .iter()
            .filter(|p| p.video.is_none())
            .map(|p| {
                (
                    p.player_id,
                    p.generation,
                    p.destination(),
                    p.remembered(),
                    p.pinned,
                    p.suspended,
                    p.opening,
                    p.detach_when_ready.is_some(),
                    p.host.map(|h| h.window_id()),
                    #[cfg(unix)]
                    (
                        p.visual.active(),
                        p.visual.ready,
                        p.visual.surface.is_some(),
                    ),
                )
            })
            .collect::<Vec<_>>();
        crate::mcp_session::digest_hex(&format!("{pages:?}"))
    }

    /// Drop network controllers only. Group selections, pending native callbacks,
    /// embedded players and detached video windows follow identity, not indices.
    pub(super) fn disable_web_viewer(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.web.items.iter().all(|p| p.video.is_some()) {
            return;
        }
        let replacement = |i: usize| {
            let item = self.web.items.get(i)?;
            if item.video.is_some() {
                return self.web.key(i);
            }
            let owner = self.page_owner(i);
            (i + 1..self.web.items.len())
                .chain((0..i).rev())
                .find(|&j| {
                    self.web.items[j].video.is_some() && Arc::ptr_eq(self.page_owner(j), owner)
                })
                .and_then(|j| self.web.key(j))
        };
        let active = self.web.active.and_then(replacement);
        let lost_active = self.web.active.is_some() && active.is_none();
        let parked = std::iter::once(&self.main_links[1])
            .chain(
                self.grid
                    .branches
                    .iter()
                    .map(|(_, pane)| &pane.branch_links),
            )
            .map(|row| self.row_web(row).and_then(replacement))
            .collect::<Vec<_>>();
        let mut lost_peer = false;
        for (row, next) in std::iter::once(&mut self.main_links[1])
            .chain(
                self.grid
                    .branches
                    .iter_mut()
                    .map(|(_, pane)| &mut pane.branch_links),
            )
            .zip(parked)
        {
            lost_peer |= row.web.is_some() && next.is_none();
            row.web = next;
        }
        self.web.items.retain_mut(|page| {
            if page.video.is_some() {
                return true;
            }
            if let Some(host) = page.host.take() {
                cx.defer(move |cx| {
                    let _ = host.update(cx, |_, w, _| w.remove_window());
                });
            }
            page.hide();
            false
        });
        self.web.active = active.and_then(|key| self.web.locate(&key));
        self.update_web_visibility();
        if lost_peer || lost_active {
            self.settle_groups(w, cx);
        }
        if lost_active {
            self.focus_document(w, cx);
        }
        cx.notify();
    }

    pub(super) fn update_web_visibility(&mut self) {
        // A merged or closed group hands its remaining tabs to the current row.
        for i in 0..self.web.items.len() {
            let group = Arc::downgrade(self.page_owner(i));
            self.web.items[i].group = group;
        }
        let now: Vec<_> = self
            .parked_pages()
            .filter(|_| !self.group_zoomed())
            .collect();
        for key in std::mem::take(&mut self.web.previous_peers) {
            if let Some(old) = self.web.locate(&key)
                && Some(old) != self.web.active
                && !now.contains(&old)
            {
                self.web.items[old].hide();
            }
        }
        self.web.previous_peers = now
            .into_iter()
            .map(|i| Rc::downgrade(&self.web.items[i].life))
            .collect();
    }
    pub(super) fn peer_web_view(&self, i: usize, target: PaneTarget, cx: &Context<Self>) -> Div {
        let p = &self.web.items[i];
        if p.suspended {
            return self.suspended_page(i, cx);
        }
        let title = if p.title.is_empty() { &p.url } else { &p.title };
        let key = Rc::downgrade(&p.life);
        let area = div().flex().flex_col().flex_1().min_h_0().min_w_0().child(
            div()
                .id(("web-group", i))
                .px_3()
                .py_1()
                .cursor_pointer()
                .hover(|d| d.bg(rgba(0x88888835)))
                .child(format!("↗  {}", title.chars().take(55).collect::<String>()))
                .on_click(cx.listener(move |desk, _, w, cx| {
                    let shown = match target {
                        PaneTarget::Secondary => desk.peer_web(),
                        PaneTarget::Branch(_) => target
                            .pane(desk)
                            .and_then(|pane| desk.row_web(&pane.branch_links)),
                        PaneTarget::Active => None,
                    };
                    if shown.is_some() && shown == desk.web.locate(&key) {
                        target.focus(desk, w, cx);
                    }
                })),
        );
        if p.host.is_some() {
            return area.child("Открыто в отдельном окне");
        }
        if let Some(content) = self.attachment_content(i, cx) {
            return area.child(content);
        }
        p.content(
            area,
            i,
            self.web_obscured(),
            &self.workspace.web_folder,
            cx.weak_entity(),
            self.accent(),
            self.view_focus.clone(),
            self.appearance.language,
        )
    }
    pub(super) fn web_obscured(&self) -> bool {
        self.tab_menu
            || self.picker.is_some()
            || self.manager.is_some()
            || self.zoom.is_some()
            || self.mark_edit.is_some()
            || self.rename.is_some()
            || self.drafts.is_some()
            || self.trash.is_some()
            || self.pairing.is_some()
            || self.clip.is_some()
            || self.proposal.is_some()
            || self.publish.is_some()
            || self.slides.is_some()
            || self.wiki.popup.is_some()
            || self.hover.is_some()
    }
    pub(super) fn open_web(&mut self, raw: &str, w: &mut Window, cx: &mut Context<Self>) {
        if let Err(message) = self.try_open_web(raw, w, cx) {
            self.status = messages::display(&message, self.appearance.language);
            cx.notify();
        }
    }

    pub(super) fn try_open_web(
        &mut self,
        raw: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !self.workspace.web {
            return Err("Веб-просмотр выключен".into());
        }
        let url = vault::web::address(raw)?;
        if vault::web::Filter::parse(&self.workspace.web_domains)?.blocks(&url) {
            return Err("Домен заблокирован в настройках".into());
        }
        let count = self.web.items.len();
        self.open_view(url, None, Default::default(), LoadMode::Page, w, cx);
        if self.web.items.len() == count {
            return Err(self.status.clone());
        }
        Ok(())
    }
    pub(super) fn video_launch_result(
        &self,
        path: &str,
        time: vault::MediaTime,
    ) -> vault::Result<()> {
        let i = self
            .video_index(path, time)
            .ok_or_else(|| self.status.clone())?;
        let page = &self.web.items[i];
        if page.failed {
            Err(messages::display(&page.message, self.appearance.language))
        } else {
            Ok(())
        }
    }

    pub(super) fn video_launch_state(
        &self,
        path: &str,
        time: vault::MediaTime,
        window: bool,
    ) -> (bool, bool) {
        let page = self.video_index(path, time).map(|i| &self.web.items[i]);
        let suspended = page.is_some_and(|p| p.suspended);
        let detached = page.is_some_and(|p| p.host.is_some() || p.detach_when_ready.is_some())
            || (window && !suspended);
        (detached, suspended)
    }

    pub(super) fn video_window(&self, path: &str) -> Option<AnyWindowHandle> {
        self.video_window_at(path, Default::default())
    }

    pub(super) fn video_window_at(
        &self,
        path: &str,
        time: vault::MediaTime,
    ) -> Option<AnyWindowHandle> {
        self.web.items[self.video_index(path, time)?].host
    }

    pub(super) fn video_in_window(&mut self, path: String, w: &mut Window, cx: &mut Context<Self>) {
        self.video_in_window_at(path, Default::default(), w, cx)
    }

    pub(super) fn video_in_window_at(
        &mut self,
        path: String,
        time: vault::MediaTime,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = if let Some(i) = self.video_index(&path, time) {
            i
        } else {
            self.open_video(path.clone(), time, w, cx);
            let Some(i) = self.video_index(&path, time) else {
                return;
            };
            i
        };
        if self.web.items[index].suspended {
            self.focus_web_tab(index, w, cx);
            return;
        }
        let page = &mut self.web.items[index];
        if page.browser.is_some() || page.portable.is_some() {
            self.detach_page(index, w, cx);
        } else if !page.failed {
            page.detach_when_ready = Some((w.window_handle(), std::time::Instant::now()));
        } else {
            self.status = messages::display(&page.message, self.appearance.language);
            cx.notify();
        }
    }
    pub(super) fn has_video_path(&self, path: &str) -> bool {
        self.web
            .items
            .iter()
            .any(|page| page.video.as_deref() == Some(path))
    }

    pub(super) fn video_index(&self, path: &str, time: vault::MediaTime) -> Option<usize> {
        self.preferred_media_page(|page| page.matches_video(path, time))
    }
    // Explicit navigation to a local segment creates an independent player.
    // Splitting an existing player still uses the suspended duplicate path.
    pub(crate) fn split_media_at(
        &mut self,
        path: String,
        time: vault::MediaTime,
        down: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        self.check_open_file(&path)?;
        let lang = self.appearance.language;
        if !self.can_split_quick_file(&path)
            || !self.v.indexed_page_source(&path)
            || (self.v.local_media(&path) == Some(vault::LocalMedia::Picture) && time.is_explicit())
            || self.jump_busy(cx)
            || self.rename.is_some()
        {
            return Err(lang
                .text(
                    "Вложение недоступно для разделения",
                    "Cannot open media in a split",
                )
                .into());
        }
        self.v.explorer_target(&path)?;
        let peer = self.new_page_group(down, w, cx).ok_or_else(|| {
            lang.text("Не удалось разделить группу", "Could not split group")
                .to_owned()
        })?;
        self.dismiss_picker(w, cx);
        let page = self.make_page(
            String::new(),
            Some(path.clone()),
            time,
            LoadMode::Probe,
            Rc::new(()),
            w,
            cx,
        );
        self.install_peer_page(peer, page, cx)?;
        self.visit_document(&path);
        w.activate_window();
        Ok(())
    }

    pub(super) fn open_video(
        &mut self,
        path: String,
        time: vault::MediaTime,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(i) = self.video_index(&path, time) {
            self.focus_web_tab(i, w, cx);
            return;
        }
        self.open_view(String::new(), Some(path), time, LoadMode::Page, w, cx)
    }
    pub(super) fn open_view(
        &mut self,
        url: String,
        video: Option<String>,
        time: vault::MediaTime,
        mode: LoadMode,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if video
            .as_deref()
            .is_some_and(|p| self.block_removing_file(p, cx))
        {
            return;
        }
        if (video.is_none() && !self.workspace.web) || !self.guard_file_edit(cx) {
            return;
        }
        if !self.sync(w, cx) {
            return;
        }
        let page = self.make_page(url, video, time, mode, Rc::new(()), w, cx);
        self.install_synced_page(page, w, cx);
    }

    fn install_synced_page(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.web.items.len();
        self.web.items.push(page);
        self.activate_synced_page(index, w, cx);
    }

    fn start_page(
        &self,
        url: String,
        video: Option<String>,
        time: vault::MediaTime,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Page {
        self.make_page(url, video, time, LoadMode::Page, Rc::new(()), w, cx)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    fn make_page(
        &self,
        url: String,
        video: Option<String>,
        time: vault::MediaTime,
        mode: LoadMode,
        life: Rc<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Page {
        let (tx, events) = mpsc::channel();
        // WebKit attaches on first layout. Only WebView2 starts a window-bound
        // event producer while constructing the page.
        #[cfg(not(windows))]
        let _ = tx;
        let (mode, saved_playback) = match mode {
            LoadMode::Resume(state, probe) => (
                if probe {
                    LoadMode::Probe
                } else {
                    LoadMode::Page
                },
                Some(state).filter(|s| s.valid(time)),
            ),
            mode => (mode, None),
        };
        let suspended = mode == LoadMode::Suspended;
        let probing =
            mode == LoadMode::Probe && video.as_deref().is_some_and(vault::mixed_container);
        let mode = if mode == LoadMode::Probe && !probing {
            LoadMode::Page
        } else {
            mode
        };
        let attachment = probing
            || matches!(
                video.as_deref().and_then(vault::PageState::local_kind),
                Some(vault::LocalMedia::Picture | vault::LocalMedia::Audio)
            );
        let portable = !suspended
            && !attachment
            && video.is_some()
            && (!cfg!(windows) || std::env::var_os("CK_FFMPEG").is_some());
        let filter = SharedFilter::default();
        #[cfg(windows)]
        let network = filter.clone();
        #[cfg(windows)]
        if mode == LoadMode::Page && !portable && !attachment {
            if let Some(file) = video.clone() {
                let v = self.v.clone();
                let alive = Rc::downgrade(&life);
                let window = w.window_handle();
                let sender = tx.clone();
                let job = cx
                    .background_executor()
                    .spawn(async move { video::Prepared::open(&v, &file) });
                cx.spawn_in(w, async move |_, cx| {
                    let result = job.await;
                    let Some(life) = alive.upgrade() else { return };
                    let _ = window.update(cx, |_, w, cx| {
                        let launch =
                            result
                                .map_err(|e| Box::new(Event::Failed(e)))
                                .and_then(|prepared| {
                                    let profile = prepared.profile.clone();
                                    let source = prepared.attach(time, saved_playback, cx);
                                    native::start(
                                        w,
                                        &profile,
                                        String::new(),
                                        sender.clone(),
                                        &life,
                                        native::Source::Video(Rc::new(source)),
                                    )
                                    .map_err(|e| {
                                        Box::new(Event::EngineFailed(format!("WebView2 · {e}")))
                                    })
                                });
                        if let Err(event) = launch {
                            let _ = sender.send(*event);
                        }
                    });
                })
                .detach();
            } else if let Err(event) = self
                .v
                .web_profile()
                .map_err(|e| Box::new(Event::Failed(e)))
                .and_then(|path| {
                    filter.replace(
                        vault::web::Filter::parse(&self.workspace.web_domains)
                            .map_err(|e| Box::new(Event::Failed(e)))?,
                    );
                    native::start(
                        w,
                        &path,
                        url.clone(),
                        tx.clone(),
                        &life,
                        native::Source::Network(network),
                    )
                    .map_err(|e| Box::new(Event::EngineFailed(format!("WebView2 · {e}"))))
                })
            {
                let _ = tx.send(*event);
            }
        }
        let text_only = video.is_none() && (cfg!(unix) || mode == LoadMode::Reader);
        let weak = Rc::downgrade(&life);
        let (wake, commands) = async_channel::bounded(1);
        #[cfg(windows)]
        let mut fallback =
            (!portable && !attachment && !suspended && video.is_some()).then(|| wake.clone());
        let mut player = portable.then(|| portable::Player::new(wake, time));
        if let (Some(player), Some(path)) = (&mut player, video.as_ref()) {
            if let Some(state) = saved_playback {
                player.restore(state);
            }
            player.prepare(self.v.clone(), path.clone(), cx);
        }
        static NEXT_PLAYER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let mut page = Page {
            saved_playback,
            suspended,
            remembered: None,
            group: Arc::downgrade(&self.main_links[0].group),
            text_only,
            #[cfg(unix)]
            visual: Default::default(),
            nav: Default::default(),
            selection: Default::default(),
            find: None,
            pinned: false,
            #[cfg(windows)]
            transport: Default::default(),
            player_id: NEXT_PLAYER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            presented: Default::default(),
            fullscreen: Default::default(),
            filter,
            title: video
                .as_deref()
                .and_then(|p| p.rsplit('/').next())
                .unwrap_or_default()
                .into(),
            video,
            audio_only: false,
            probing,
            time,
            url,
            portable: player,
            message: if portable {
                String::new()
            } else {
                "Открытие…".into()
            },
            loaded: false,
            blocked: 0,
            text: None,
            generation: 0,
            reader_pending: false,
            selection_required: false,
            #[cfg(windows)]
            resume_reader: false,
            browser: None,
            events,
            #[cfg(windows)]
            tx,
            life,
            host: None,
            #[cfg(windows)]
            shortcuts: None,
            opening: false,
            detach_when_ready: None,
            window_placement: Default::default(),
            failed: false,
            engine_failed: false,
        };
        if probing {
            self.probe_group_media(&page, w, cx);
            return page;
        }
        if suspended || attachment {
            page.loaded = !suspended;
            page.message.clear();
            return page;
        }
        if text_only {
            page.title = page.url.chars().take(100).collect();
            match vault::web::Filter::parse(&self.workspace.web_domains) {
                Ok(filter) => {
                    page.filter.replace(filter);
                    page.load_text(cx);
                    #[cfg(unix)]
                    if mode == LoadMode::Page {
                        page.visual.request_page();
                    }
                }
                Err(error) => {
                    page.failed = true;
                    page.message = error;
                }
            }
            return page;
        }
        cx.spawn(async move |this, cx| {
            #[cfg(windows)]
            let mut portable = portable;
            loop {
                if portable {
                    if commands.recv().await.is_err() {
                        break;
                    }
                } else {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(100))
                        .await;
                }
                let Some(life) = weak.upgrade() else { break };
                if this
                    .update(cx, |s, cx| {
                        if let Some(p) = s
                            .web
                            .items
                            .iter_mut()
                            .chain(s.web.inline.iter_mut().map(|i| &mut i.page))
                            .chain(s.web.windows.values_mut().map(|i| &mut i.page))
                            .find(|p| Rc::ptr_eq(&life, &p.life))
                        {
                            let changed = p.poll(&s.v, cx);
                            // An MCP read can consume the failure before this wake.
                            #[cfg(windows)]
                            let changed = if fallback.is_some() && p.try_video_fallback(&mut fallback, &s.v, cx) {
                                portable = true;
                                true
                            } else { changed };
                            if changed {
                                cx.notify()
                            }
                            if let Some((_, since)) = p.detach_when_ready
                                && p.browser.is_none()
                                && p.portable.is_none()
                                && (p.failed || since.elapsed() >= std::time::Duration::from_secs(30))
                            {
                                p.detach_when_ready = None;
                                s.status = if p.failed {
                                    messages::display(&p.message, s.appearance.language)
                                } else {
                                    s.appearance.language.text(
                                        "Окно не открылось за 30 секунд. Страница оставлена во вкладке.",
                                        "Window did not open within 30 seconds. Page kept in a tab.",
                                    ).into()
                                };
                                cx.notify();
                            }
                            if (p.browser.is_some() || p.portable.is_some())
                                && let Some((owner, _)) = p.detach_when_ready.take()
                            {
                                let key = Rc::downgrade(&life);
                                cx.spawn(async move |desk, cx| {
                                    let _ = owner.update(cx, |_, w, cx| {
                                        let _ = desk.update(cx, |s, cx| {
                                            if let Some(i) = s.web.locate(&key) {
                                                s.detach_page(i, w, cx);
                                            }
                                        });
                                    });
                                })
                                .detach();
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        page
    }
    pub(super) fn focus_web_tab(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if i >= self.web.items.len() {
            return;
        }
        let owner = self.page_owner(i).clone();
        let _ = self.place_page(i, &owner, w, cx);
    }

    pub(super) fn place_page(
        &mut self,
        i: usize,
        group: &Arc<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let key = self.web.key(i).ok_or("Page closed")?;
        if self.review.is_some()
            || self.move_progress.is_some()
            || self.tabs.iter().any(|t| t.e.read(cx).is_composing())
        {
            return Err("Finish editing before changing pages");
        }
        if !Arc::ptr_eq(group, &self.main_links[0].group) {
            let target = if self.split.is_some() && Arc::ptr_eq(group, &self.main_links[1].group) {
                PaneTarget::Secondary
            } else {
                let (_, pane) = self
                    .grid
                    .branches
                    .iter()
                    .find(|(_, p)| Arc::ptr_eq(group, &p.branch_links.group))
                    .ok_or("Group closed")?;
                PaneTarget::Branch(pane.mirror.entity_id())
            };
            if !target.focus(self, w, cx) || !Arc::ptr_eq(group, &self.main_links[0].group) {
                return Err("Cannot activate destination group");
            }
        }
        let page = self.web.locate(&key).ok_or("Page closed")?;
        if self.web.active != Some(page) || !Arc::ptr_eq(self.page_owner(page), group) {
            self.select_web(page, w, cx);
        }
        if self.web.active != Some(page) || !Arc::ptr_eq(self.page_owner(page), group) {
            return Err("Cannot select page");
        }
        self.view_focus.focus(w, cx);
        Ok(())
    }

    pub(super) fn select_web(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !self.guard_file_edit(cx) {
            return;
        }
        if i >= self.web.items.len() || !self.sync(w, cx) {
            return;
        }
        self.activate_synced_page(i, w, cx);
    }

    fn activate_synced_page(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.web.leave();
        self.leave_board();
        self.leave_base();
        self.leave_graph();
        self.unpark_page(i);
        self.web.items[i].group = Arc::downgrade(&self.main_links[0].group);
        self.web.active = Some(i);
        if let Some(path) = self.web.items[i].video.clone() {
            self.visit_document(&path);
        }
        self.view_focus.focus(w, cx);
        cx.notify()
    }
    pub(super) fn web_op(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.web.active else { return };
        self.page_op(i, op, w, cx)
    }
    fn can_clip_reader(&self, i: usize, cx: &App) -> bool {
        self.can_save_reader(i, cx) && self.enabled(&Cmd::ImportClip)
    }

    fn can_save_reader(&self, i: usize, cx: &App) -> bool {
        self.workspace.web
            && self.web.items.get(i).and_then(Page::copy_source).is_some()
            && !self.web_obscured()
            && !self.mcp_dialog_open()
            && !self.jump_busy(cx)
            && !self.window_move_pending()
            && !cx.has_active_drag()
    }

    fn clip_reader(
        &mut self,
        i: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.can_clip_reader(i, cx) {
            return Err("Web clip unavailable. Refresh desktop_web");
        }
        let page = &self.web.items[i];
        let source = page.host;
        let text = page.copy_source().ok_or("Reader text unavailable")?;
        let clip = match vault::web::Clip::from_reader(&page.url, &page.title, text) {
            Ok(clip) => clip,
            Err(error) => {
                self.web.items[i].message = error;
                cx.notify();
                return Err("Cannot prepare clip. Refresh desktop_web for the message");
            }
        };
        let offset = page.selected().map_or(0, |range| range.start);
        let variant = clip.reader_links(offset, &page.nav.links, &page.filter.borrow());
        self.show_clip(clip, source, variant, w, cx);
        if self.clip.is_none() {
            return Err("Could not open web clip review");
        }
        if source.is_some() {
            w.activate_window();
        }
        Ok(())
    }

    fn save_reader_copy(
        &mut self,
        i: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if !self.can_save_reader(i, cx) {
            return None;
        }
        let p = self.web.items.get_mut(i)?;
        let text = p.copy_source()?;
        let draft = self.v.prepare_page_localized(
            &self.workspace.web_folder,
            &p.url,
            &p.title,
            text,
            self.appearance.language,
        );
        let path = match draft.and_then(|draft| Arc::make_mut(&mut self.v).save_clip(draft)) {
            Ok(path) => path,
            Err(error) => {
                p.message = error;
                cx.notify();
                return None;
            }
        };
        p.generation = p.generation.wrapping_add(1);
        p.message = format!("Копия сохранена · {path}");
        if p.host.is_none() {
            self.open(path.clone(), w, cx);
        }
        cx.notify();
        Some(path)
    }

    #[cfg(windows)]
    fn open_reader_in_webview(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let p = &self.web.items[i];
        if !p.loaded || p.reader_pending || p.filter.borrow().blocks(&p.url) {
            return;
        }
        let create = |window: &mut Window, cx: &mut Context<Self>| {
            self.make_page(
                p.url.clone(),
                None,
                Default::default(),
                LoadMode::Page,
                p.life.clone(),
                window,
                cx,
            )
        };
        let next = if let Some(host) = p.host {
            let Some(desk) = cx.weak_entity().upgrade() else {
                return;
            };
            let url = p.url.clone();
            let life = p.life.clone();
            cx.defer(move |cx| {
                let _ = host.update(cx, |_, window, cx| {
                    desk.update(cx, |s, cx| {
                        let Some(i) = s
                            .web
                            .items
                            .iter()
                            .position(|page| Rc::ptr_eq(&page.life, &life))
                        else {
                            return;
                        };
                        let p = &s.web.items[i];
                        if !p.text_only
                            || !p.loaded
                            || p.host != Some(host)
                            || p.url != url
                            || p.filter.borrow().blocks(&url)
                        {
                            return;
                        }
                        let next = s.make_page(
                            url,
                            None,
                            Default::default(),
                            LoadMode::Page,
                            life,
                            window,
                            cx,
                        );
                        s.replace_reader(i, next, cx);
                    });
                });
            });
            return;
        } else {
            create(w, cx)
        };
        self.replace_reader(i, next, cx);
    }

    #[cfg(windows)]
    fn replace_reader(&mut self, i: usize, mut next: Page, cx: &mut Context<Self>) {
        let page = &self.web.items[i];
        next.group = page.group.clone();
        next.pinned = page.pinned;
        next.remembered = page.remembered.clone();
        next.host = page.host;
        next.generation = page.generation.wrapping_add(1);
        self.web.items[i] = next;
        cx.notify();
    }

    pub(super) fn active_web_history(&self, back: bool) -> Option<bool> {
        let i = self.web.active?;
        Some(
            self.web.items.get(i).is_some_and(|p| {
                !p.suspended && p.can_move(if back { Op::Back } else { Op::Forward })
            }),
        )
    }

    pub(super) fn page_op(&mut self, i: usize, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let p = &mut self.web.items[i];
        if p.suspended && !matches!(op, Op::Pin | Op::Close) {
            return;
        }
        if let Op::Save(target) | Op::Clip(target) = op {
            if p.poll(&self.v, cx) {
                cx.notify();
            }
            if target != p.reader_target() || !p.presented.get() {
                return;
            }
        }
        match op {
            Op::Pin => {
                p.pinned = !p.pinned;
                cx.notify();
                return;
            }
            Op::Fullscreen if p.is_video() => {
                self.video_fullscreen(i, true, w, cx);
                return;
            }
            Op::Dock => {
                self.dock_web(i, w, cx);
                return;
            }
            Op::Close => {
                if let Some(host) = p.host.take() {
                    cx.defer(move |cx| {
                        let _ = host.update(cx, |_, w, _| w.remove_window());
                    });
                }
                let closed = self.web.items[i].closed(reopen::Place::page(self, i));
                self.remember_closed(closed);
                self.unpark_page(i);
                if self.web.active != Some(i) {
                    self.web.items.remove(i);
                    if let Some(active) = &mut self.web.active {
                        *active -= usize::from(*active > i);
                    }
                    cx.notify();
                    return;
                }
                self.web.leave();
                self.web.items.remove(i);
                let next = (i..self.web.items.len())
                    .chain((0..i).rev())
                    .find(|&n| Arc::ptr_eq(self.page_owner(n), &self.main_links[0].group));
                if let Some(next) = next {
                    self.select_web(next, w, cx)
                } else if self.split.is_some() {
                    self.settle_groups(w, cx);
                    self.focus_document(w, cx)
                } else {
                    self.focus_document(w, cx)
                }
            }
            _ if p.video.is_some() => return,
            Op::External => {
                if let Ok(url) = vault::web::address(&p.url)
                    && !p.filter.borrow().blocks(&url)
                {
                    let lang = self.appearance.language;
                    let note = lang.text(
                        "Открыть в системном браузере? Там фильтр CheKakObs не действует.",
                        "Open in the system browser? The CheKakObs filter will not apply there.",
                    );
                    if rfd::MessageDialog::new()
                        .set_title(lang.text("Открыть ссылку", "Open link"))
                        .set_description(format!("{note}\n{url}"))
                        .set_buttons(rfd::MessageButtons::YesNo)
                        .show()
                        == rfd::MessageDialogResult::Yes
                    {
                        cx.open_url(&url);
                    }
                }
            }
            Op::Reader | Op::Reload if p.reader_pending => return,
            Op::Find if !p.can_find_page() => return,
            #[cfg(unix)]
            Op::Find if p.visual.active() => {
                p.find_in_visual(p.host.unwrap_or(self.settings_owner), cx);
                return;
            }
            Op::Find if p.text.is_some() => {
                self.open_web_find_field(i, w, cx);
                return;
            }
            Op::Back | Op::Forward if !p.can_move(op) => return,
            #[cfg(windows)]
            Op::Reader | Op::Reload if p.can_retry_as_text() => {
                match vault::web::Filter::parse(&self.workspace.web_domains) {
                    Ok(filter) if !filter.blocks(&p.url) => {
                        p.filter.replace(filter);
                        p.engine_failed = false;
                        p.text_only = true;
                        p.load_text(cx);
                    }
                    Ok(_) => p.message = "Домен заблокирован в настройках".into(),
                    Err(error) => p.message = error,
                }
            }
            Op::Reload if p.text_only => p.load_text(cx),
            Op::Back | Op::Forward
                if p.text_only || (p.reader_visible() && p.has_reader_history(op)) =>
            {
                p.history(op, cx)
            }
            #[cfg(unix)]
            Op::Reader if p.text_only => p.toggle_visual(cx),
            #[cfg(windows)]
            Op::Reader if p.text_only => {
                self.open_reader_in_webview(i, w, cx);
                return;
            }
            Op::Reader if p.text.is_some() => {
                #[cfg(windows)]
                if p.nav.native_anchor_changed(&p.url)
                    && let Some(view) = &p.browser
                    && let Err(error) = view.navigate_reader(&p.url)
                {
                    p.message = error.to_string();
                    cx.notify();
                    return;
                }
                p.nav = Default::default();
                p.text = None;
                p.find = None;
                p.selection = Default::default();
                p.message.clear()
            }
            Op::Clip(_) => {
                let _ = self.clip_reader(i, w, cx);
            }
            Op::Save(_) => {
                self.save_reader_copy(i, w, cx);
            }
            #[cfg(windows)]
            _ => {
                if let Some(view) = &p.browser {
                    if matches!(op, Op::Reader) && (!p.loaded || p.reader_pending) {
                        return;
                    }
                    let find_host = matches!(op, Op::Find).then(|| FindRequest {
                        window: p.host.unwrap_or(w.window_handle()),
                        detached: p.host.is_some(),
                        lang: self.appearance.language,
                    });
                    if let Err(e) = view.run(op, p.tx.clone(), p.generation, find_host) {
                        p.message = e.to_string()
                    } else if matches!(op, Op::Reload) && p.reader_visible() {
                        p.remember_reader_reload();
                    } else if matches!(op, Op::Reader | Op::Find) {
                        p.reader_pending = true;
                        p.message = self
                            .appearance
                            .language
                            .text("Подготовка текста…", "Preparing text…")
                            .into();
                    }
                }
            }
            #[cfg(not(windows))]
            _ => {}
        }
        cx.notify()
    }
    pub(super) fn web_view(&self, i: usize, cx: &Context<Self>) -> Div {
        let lang = self.appearance.language;
        let p = &self.web.items[i];
        if p.suspended {
            return self.suspended_page(i, cx);
        }
        if p.host.is_some() {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .child(p.title.clone())
                .child(
                    self.btn(
                        140008,
                        lang.text("Перейти в отдельное окно ↗", "Go to window ↗")
                            .into(),
                        Cmd::Popout,
                        cx,
                    ),
                )
                .child(self.btn(
                    140009,
                    lang.text("Вернуть вкладку", "Dock tab").into(),
                    Cmd::WebOp(Op::Dock),
                    cx,
                ));
        }
        if let Some(content) = self.attachment_content(i, cx) {
            return content;
        }
        let mut bar = div().flex().items_center().gap_1().px_2().bg(self.panel());
        let button = |id, label: &str, op| self.btn(id, label.to_owned(), Cmd::WebOp(op), cx);
        if let Some(path) = &p.video {
            bar = bar
                .child(div().flex_1().min_w_0().truncate().child(format!(
                    "{} · {path}{}",
                    lang.text("Видео", "Video"),
                    p.time.fragment()
                )))
                .children(p.timestamp_button(cx.weak_entity(), lang))
                .when(p.portable.is_some() || p.browser.is_some(), |b| {
                    b.child(button(
                        140010,
                        lang.text("На весь экран", "Full screen"),
                        Op::Fullscreen,
                    ))
                });
        } else {
            bar = bar
                .when(p.can_move(Op::Back), |b| {
                    b.child(button(140001, "←", Op::Back))
                })
                .when(p.can_move(Op::Forward), |b| {
                    b.child(button(140002, "→", Op::Forward))
                })
                .child(button(140003, "↻", Op::Reload))
                .child(button(140011, "↗", Op::External))
                .child(
                    div()
                        .id("web-url")
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .cursor_pointer()
                        .child(p.url.clone())
                        .on_click(cx.listener(|s, _, w, cx| s.action(Cmd::Web, w, cx))),
                )
                .when(p.can_find_page(), |b| {
                    b.child(button(140012, lang.text("Найти", "Find"), Op::Find))
                })
                .when(p.can_toggle_reader(), |b| {
                    b.child(button(
                        140004,
                        if p.showing_reader() {
                            lang.text("Страница", "Page")
                        } else {
                            lang.text("Чтение", "Reader")
                        },
                        Op::Reader,
                    ))
                });
        }
        if self.workspace.bookmarks_enabled && p.loaded {
            let button = self.tool(140007, Icon::Bookmark, Cmd::Bookmark, cx);
            #[cfg(all(test, windows))]
            let button = div().relative().flex_none().child(button).child(
                canvas(
                    |_, _, _| (),
                    |bounds, _, _, _| {
                        crate::smoke::WEB_MARK.with(|p| p.set(Some(bounds.center())));
                    },
                )
                .absolute()
                .inset_0(),
            );
            bar = bar.child(button);
        }
        if p.reader_visible() {
            bar = bar
                .when(self.can_save_reader(i, cx), |bar| {
                    bar.child(button(
                        140005,
                        if p.selected().is_some() {
                            lang.text("Сохранить выделение", "Save selection")
                        } else {
                            lang.text("Сохранить копию", "Save copy")
                        },
                        Op::Save(p.reader_target()),
                    ))
                })
                .when(self.can_clip_reader(i, cx), |bar| {
                    bar.child(button(
                        140008,
                        if p.selected().is_some() {
                            lang.text("Вырезка выделения…", "Clip selection…")
                        } else {
                            lang.text("Вырезка…", "Clip…")
                        },
                        Op::Clip(p.reader_target()),
                    ))
                })
        }
        if p.blocked > 0 {
            bar = bar.child(div().text_xs().child(format!(
                "{} · {}",
                lang.text("Блокировано", "Blocked"),
                p.blocked
            )))
        }
        bar = bar.child(button(140006, "×", Op::Close));
        let area = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(bar);
        p.content(
            area,
            i,
            self.web_obscured(),
            &self.workspace.web_folder,
            cx.weak_entity(),
            self.accent(),
            self.view_focus.clone(),
            self.appearance.language,
        )
    }
}
impl Page {
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep layout inputs separate from the state of the rendered view"
    )]
    fn content(
        &self,
        mut area: Div,
        i: usize,
        hidden: bool,
        folder: &str,
        desk: WeakEntity<Desk>,
        accent: Rgba,
        focus: FocusHandle,
        lang: vault::UiLanguage,
    ) -> Div {
        let p = self;
        p.presented.set(!hidden);
        #[cfg(unix)]
        if p.visual.active() && !p.visual.ready {
            area = area.child(div().px_4().py_2().child(lang.text(
                "Подготовка страницы… Нажмите «Чтение», чтобы отменить.",
                "Preparing page… Choose Reader to cancel.",
            )));
        }
        if !p.message.is_empty() {
            area = area.child(
                div()
                    .px_4()
                    .py_2()
                    .child(messages::display(&p.message, lang)),
            )
        }
        if hidden || p.text.is_some() || p.reader_pending {
            #[cfg(windows)]
            if let Some(view) = &p.browser {
                if hidden && p.video.is_some() {
                    view.pause_video()
                }
                view.place(None)
            }
        }
        if let Some(player) = &p.portable {
            if hidden {
                player.pause();
                return area;
            }
            return area
                .child(
                    div()
                        .id(("portable-video", i))
                        .min_h_0()
                        .flex_1()
                        .child(player.view(lang)),
                )
                .children(p.video_bar(lang));
        }
        #[cfg(unix)]
        if let Some(surface) = &p.visual.surface {
            if hidden {
                surface.hide();
                return area;
            }
            return area.child(surface.element());
        }
        #[cfg(unix)]
        if p.visual.active() && !p.visual.ready {
            return area;
        }
        if let Some(text) = &p.text {
            if p.nav.truncated {
                area = area.child(div().px_4().py_1().text_sm().child(lang.text(
                    "Часть ссылок недоступна в режиме чтения",
                    "Some links are unavailable in reader mode",
                )));
            }
            let destination = if folder.is_empty() {
                lang.text("Корень хранилища", "Vault root")
            } else {
                folder
            };
            let caption = p
                .nav
                .focus
                .and_then(|index| p.nav.links.get(index))
                .map(|link| link.url.clone())
                .unwrap_or_else(|| {
                    format!(
                        "{} · {destination}",
                        lang.text("Папка для копии", "Copy folder")
                    )
                });
            area = area.child(p.find_bar(desk.clone(), lang, caption));
            area = area.child(
                div()
                    .id(("web-text", i))
                    .track_scroll(&p.nav.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_6()
                    .text_size(px(18.))
                    .line_height(px(29.))
                    .child(div().text_2xl().mb_4().child(p.title.clone()))
                    .child(p.body(text, desk, accent, focus)),
            )
        }
        #[cfg(windows)]
        if !hidden
            && p.text.is_none()
            && !p.reader_pending
            && let Some(view) = p.browser.clone()
        {
            area = area
                .child(browser_surface(view))
                .children(p.video_bar(lang));
        }
        area
    }
}

#[cfg(windows)]
fn browser_surface(view: Rc<Browser>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let scale = |v: Pixels| (f32::from(v) * w.scale_factor()).round() as i32;
            view.place(
                (bounds.size.width > px(0.) && bounds.size.height > px(0.)).then(|| {
                    [
                        scale(bounds.left()),
                        scale(bounds.top()),
                        scale(bounds.right()),
                        scale(bounds.bottom()),
                    ]
                }),
            )
        },
    )
    .flex_1()
    .min_h_0()
    .w_full()
}
