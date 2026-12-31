use super::*;
use std::{rc::Rc, sync::mpsc};
mod detached;
mod session;
pub(crate) use session::{PagePlan, RestorePage};
mod find;
mod inline;
#[cfg(windows)]
mod keyboard;
mod mcp;
mod page_agent;
mod portable;
mod reader;
mod selection;
#[cfg(windows)]
mod site;
#[cfg(not(windows))]
mod site_portable;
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

#[derive(Clone, Copy)]
pub(super) enum Op {
    Back,
    Forward,
    Reload,
    Reader,
    Save,
    Clip,
    Close,
    Dock,
    Fullscreen,
    Pin,
}
#[cfg_attr(not(windows), allow(dead_code))]
enum Event {
    Ready(Browser),
    VideoReady,
    Blocked,
    Loading,
    Loaded(String, String),
    Failed(String),
    Text(u64, Option<(bool, bool, String)>),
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

    pub fn update_filter(&self, filter: vault::web::Filter) {
        for page in self.items.iter().filter(|p| p.video.is_none()) {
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
pub(super) struct Page {
    remembered: Option<String>,
    pub(crate) suspended: bool,
    // The row, not its current role or its selected tab, owns this page.
    group: std::sync::Weak<()>,
    pub pinned: bool,
    filter: SharedFilter,
    pub url: String,
    pub video: Option<String>,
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
    text_only: bool,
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
    failed: bool,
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
    fn poll(&mut self, v: &Arc<Vault>, markdown: bool, cx: &mut Context<Desk>) -> bool {
        if let (Some(player), Some(path)) = (&mut self.portable, &self.video) {
            return player.poll(v, path, self.time, markdown, cx);
        }
        let mut dirty = false;
        while let Ok(event) = self.events.try_recv() {
            dirty = true;
            match event {
                Event::Ready(browser) => self.browser = Some(Rc::new(browser)),
                Event::VideoReady => self.message.clear(),
                Event::Blocked => self.blocked += 1,
                Event::Loading => {
                    self.failed = false;
                    self.find = None;
                    self.selection = Default::default();
                    self.reader_pending = false;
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
                    self.message.clear()
                }
                Event::Failed(s) => {
                    self.find = None;
                    self.selection = Default::default();
                    self.reader_pending = false;
                    self.failed = true;
                    self.loaded = false;
                    self.message = s;
                    self.text = None;
                }
                Event::Text(g, text) if g == self.generation && self.loaded => {
                    self.reader_pending = false;
                    self.find = None;
                    self.selection = Default::default();
                    self.nav = Default::default();
                    self.generation = self.generation.wrapping_add(1);
                    let (selection, too_long, body) = text.unwrap_or_default();
                    self.text = (!body.trim().is_empty()).then_some(body);
                    self.message = if too_long {
                        "Текст слишком большой. Выделите нужный фрагмент и откройте чтение снова."
                            .into()
                    } else if self.text.is_none() {
                        "Нет текста для чтения".into()
                    } else if selection {
                        "В копию войдёт только выделенный фрагмент".into()
                    } else {
                        String::new()
                    };
                }
                _ => {}
            }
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
        self.peer_web().into_iter().chain(
            self.grid
                .branches
                .iter()
                .filter_map(|(_, pane)| self.row_web(&pane.branch_links)),
        )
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
                (pages + 1, windows + usize::from(p.host.is_some()))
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
            .filter(|_| self.graph.is_none())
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
            self.status = message;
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
        if !cfg!(windows) {
            if vault::web::Filter::parse(&self.workspace.web_domains)?.blocks(&url) {
                return Err("Домен заблокирован в настройках".into());
            }
            use rfd::MessageDialogResult as Answer;
            let lang = self.appearance.language;
            let inside = lang.text("Читать здесь", "Read here");
            let outside = lang.text("В браузере", "Open in browser");
            let note=lang.text("Загрузить только текст страницы? В системном браузере фильтр CheKakObs не действует.",
                "Load page text only? The system browser does not apply the CheKakObs filter.");
            let answer = rfd::MessageDialog::new()
                .set_title(lang.text("Открыть ссылку", "Open link"))
                .set_description(format!("{note}\n{url}"))
                .set_buttons(rfd::MessageButtons::YesNoCancelCustom(
                    inside.into(),
                    outside.into(),
                    lang.text("Отмена", "Cancel").into(),
                ))
                .show();
            match answer {
                Answer::Yes => {}
                Answer::Custom(label) if label == inside => {}
                Answer::No => {
                    cx.open_url(&url);
                    return Ok(());
                }
                Answer::Custom(label) if label == outside => {
                    cx.open_url(&url);
                    return Ok(());
                }
                _ => return Err("Открытие страницы отменено".into()),
            }
        }
        let count = self.web.items.len();
        self.open_view(url, None, Default::default(), w, cx);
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
            Err(page.message.clone())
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
        let index = if let Some(i) = self
            .web
            .items
            .iter()
            .position(|p| p.video.as_ref() == Some(&path) && p.time == time)
        {
            i
        } else {
            self.open_video(path.clone(), time, w, cx);
            let Some(i) = self
                .web
                .items
                .iter()
                .position(|p| p.video.as_ref() == Some(&path) && p.time == time)
            else {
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
            self.status = page.message.clone();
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
        self.web
            .items
            .iter()
            .position(|page| page.video.as_deref() == Some(path) && page.time == time)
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
        self.open_view(String::new(), Some(path), time, w, cx)
    }
    pub(super) fn open_view(
        &mut self,
        url: String,
        video: Option<String>,
        time: vault::MediaTime,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if (video.is_none() && !self.workspace.web) || !self.guard_file_edit(cx) {
            return;
        }
        if !self.sync(w, cx) {
            return;
        }
        let page = self.start_page(url, video, time, w, cx);
        let id = self.web.items.len();
        self.web.items.push(page);
        self.select_web(id, w, cx);
    }
    fn start_page(
        &self,
        url: String,
        video: Option<String>,
        time: vault::MediaTime,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Page {
        self.make_page(url, video, time, false, Rc::new(()), w, cx)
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
        suspended: bool,
        life: Rc<()>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Page {
        let (tx, events) = mpsc::channel();
        let portable = !suspended
            && video.is_some()
            && (!cfg!(windows) || std::env::var_os("CK_FFMPEG").is_some());
        let filter = SharedFilter::default();
        #[cfg(windows)]
        let network = filter.clone();
        #[cfg(windows)]
        if !suspended && !portable {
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
                        let launch = result.and_then(|prepared| {
                            let profile = prepared.profile.clone();
                            let source = prepared.attach(time, cx);
                            native::start(
                                w,
                                &profile,
                                String::new(),
                                sender.clone(),
                                &life,
                                native::Source::Video(Rc::new(source)),
                            )
                            .map_err(|e| format!("WebView2 · {e}"))
                        });
                        if let Err(message) = launch {
                            let _ = sender.send(Event::Failed(message));
                        }
                    });
                })
                .detach();
            } else if let Err(message) = self.v.web_profile().and_then(|path| {
                filter.replace(vault::web::Filter::parse(&self.workspace.web_domains)?);
                native::start(
                    w,
                    &path,
                    url.clone(),
                    tx.clone(),
                    &life,
                    native::Source::Network(network),
                )
                .map_err(|e| format!("WebView2 · {e}"))
            }) {
                let _ = tx.send(Event::Failed(message));
            }
        }
        let text_only = !cfg!(windows) && video.is_none();
        let weak = Rc::downgrade(&life);
        let (wake, commands) = async_channel::bounded(1);
        let mut player = portable.then(|| portable::Player::new(wake, time));
        if let (Some(player), Some(path)) = (&mut player, video.as_ref()) {
            player.prepare(self.v.clone(), path.clone(), cx);
        }
        static NEXT_PLAYER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let mut page = Page {
            suspended,
            remembered: None,
            group: Arc::downgrade(&self.main_links[0].group),
            text_only,
            nav: Default::default(),
            selection: Default::default(),
            find: None,
            pinned: false,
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
            failed: false,
        };
        if suspended {
            page.message.clear();
            return page;
        }
        if text_only {
            page.title = page.url.chars().take(100).collect();
            match vault::web::Filter::parse(&self.workspace.web_domains) {
                Ok(filter) => {
                    page.filter.replace(filter);
                    page.load_text(cx);
                }
                Err(error) => {
                    page.failed = true;
                    page.message = error;
                }
            }
            return page;
        }
        cx.spawn(async move |this, cx| {
            let mut running = false;
            loop {
                if portable && !running {
                    if commands.recv().await.is_err() {
                        break;
                    }
                } else {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(if portable {
                            24
                        } else {
                            100
                        }))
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
                            if p.poll(&s.v, s.workspace.links.markdown, cx) {
                                cx.notify()
                            }
                            running = p.portable.as_ref().is_some_and(portable::Player::running);
                            if let Some((_, since)) = p.detach_when_ready
                                && p.browser.is_none()
                                && (p.failed || since.elapsed() >= std::time::Duration::from_secs(30))
                            {
                                p.detach_when_ready = None;
                                s.status = if p.failed {
                                    p.message.clone()
                                } else {
                                    s.appearance.language.text(
                                        "Окно не открылось за 30 секунд. Страница оставлена во вкладке.",
                                        "Window did not open within 30 seconds. Page kept in a tab.",
                                    ).into()
                                };
                                cx.notify();
                            }
                            if p.browser.is_some()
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
                        } else {
                            running = false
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
    fn save_reader_copy(
        &mut self,
        i: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let p = self.web.items.get_mut(i)?;
        let text = p.copy_source()?;
        let path = match Arc::make_mut(&mut self.v).save_page_in(
            &self.workspace.web_folder,
            &p.url,
            &p.title,
            text,
        ) {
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

    pub(super) fn page_op(&mut self, i: usize, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let p = &mut self.web.items[i];
        if p.suspended && !matches!(op, Op::Pin | Op::Close) {
            return;
        }
        match op {
            Op::Pin => {
                p.pinned = !p.pinned;
                cx.notify();
                return;
            }
            Op::Fullscreen if p.video.is_some() => {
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
            Op::Reload if p.text_only => p.load_text(cx),
            Op::Back | Op::Forward if p.text_only => p.history(op, cx),
            Op::Reader if p.text_only => return,
            Op::Reader if p.text.is_some() => {
                p.text = None;
                p.find = None;
                p.selection = Default::default();
                p.message.clear()
            }
            Op::Clip => {
                if let Some(text) = p.copy_source() {
                    match vault::web::Clip::from_reader(&p.url, &p.title, text) {
                        Ok(clip) => self.show_clip(clip, w, cx),
                        Err(error) => p.message = error,
                    }
                }
            }
            Op::Save => {
                self.save_reader_copy(i, w, cx);
            }
            #[cfg(windows)]
            _ => {
                if let Some(view) = &p.browser {
                    if matches!(op, Op::Reader) && (!p.loaded || p.reader_pending) {
                        return;
                    }
                    if let Err(e) = view.run(op, p.tx.clone(), p.generation) {
                        p.message = e.to_string()
                    } else if matches!(op, Op::Reader) {
                        p.reader_pending = true;
                        p.message = "Подготовка текста…".into();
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
                .when(!p.text_only, |b| {
                    b.child(button(
                        140004,
                        if p.text.is_some() {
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
        if p.text.is_some() {
            bar = bar
                .child(button(
                    140005,
                    if p.selected().is_some() {
                        lang.text("Сохранить выделение", "Save selection")
                    } else {
                        lang.text("Сохранить копию", "Save copy")
                    },
                    Op::Save,
                ))
                .child(button(
                    140008,
                    if p.selected().is_some() {
                        lang.text("Вырезка выделения…", "Clip selection…")
                    } else {
                        lang.text("Вырезка…", "Clip…")
                    },
                    Op::Clip,
                ))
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
        if !p.message.is_empty() {
            area = area.child(div().px_4().py_2().child(p.message.clone()))
        }
        if hidden || p.text.is_some() {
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
            return area.child(
                div()
                    .id(("portable-video", i))
                    .min_h_0()
                    .flex_1()
                    .child(player.view()),
            );
        }
        if let Some(text) = &p.text {
            let destination = if folder.is_empty() {
                "Корень хранилища"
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
            && let Some(view) = p.browser.clone()
        {
            area = area.child(browser_surface(view));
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
