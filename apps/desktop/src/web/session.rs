use super::*;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RestorePage {
    Reuse(usize),
    Suspend,
    Invalid,
    Missing,
    Disabled,
    Limit,
}

impl RestorePage {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Reuse(_) => "reuse",
            Self::Suspend => "suspend",
            Self::Invalid => "invalid",
            Self::Missing => "missing",
            Self::Disabled => "disabled",
            Self::Limit => "limit",
        }
    }

    pub(crate) fn label(self, lang: vault::UiLanguage) -> &'static str {
        match self {
            Self::Reuse(_) => lang.text("Использовать открытую вкладку", "Reuse open tab"),
            Self::Suspend => lang.text("Восстановить без загрузки", "Restore suspended"),
            Self::Invalid => lang.text("Недоступная группа или адрес", "Invalid group or address"),
            Self::Missing => lang.text("Видео не найдено", "Video missing"),
            Self::Disabled => lang.text("Веб-просмотр выключен", "Web viewer disabled"),
            Self::Limit => lang.text(
                "Достигнут лимит сохранённых адресов",
                "Saved tab limit reached",
            ),
        }
    }
}

impl Page {
    pub(crate) fn destination(&self) -> &str {
        self.video.as_deref().unwrap_or(&self.url)
    }

    pub(crate) fn remembered(&self) -> bool {
        self.remembered.as_deref() == Some(self.destination())
    }

    pub(super) fn session_state(&self, group: usize, selected: bool) -> vault::PageState {
        vault::PageState {
            target: self.destination().to_owned(),
            video_time: self.video.as_ref().map(|_| self.time.fragment()),
            group,
            selected,
            pinned: self.pinned,
        }
    }
}

impl Desk {
    pub(crate) fn relocate_video_pages(
        &mut self,
        moves: &[(String, String)],
        cx: &mut Context<Self>,
    ) {
        for page in self
            .web
            .items
            .iter_mut()
            .chain(self.web.inline.iter_mut().map(|player| &mut player.page))
            .chain(self.web.windows.values_mut().map(|player| &mut player.page))
        {
            let Some(path) = page.video.as_deref() else {
                continue;
            };
            let Some(next) = moves
                .iter()
                .find_map(|(old, new)| vault::relocated(path, old, new))
            else {
                continue;
            };
            // Keep the existing player and its weak references. A suspended
            // page must not start a decoder as a side effect of a move.
            let remembered = page.remembered();
            page.title = next.rsplit('/').next().unwrap_or(&next).to_owned();
            page.video = Some(next.clone());
            page.remembered = remembered.then_some(next);
            page.generation = page.generation.wrapping_add(1);
            if let Some(window) = page.host {
                let title = format!("{} — CheKakObs", page.title);
                let _ = window.update(cx, |_, w, _| {
                    w.set_window_title(&title);
                    w.refresh();
                });
            }
        }
    }

    pub(crate) fn capture_pages(&self, count: usize) -> Vec<vault::PageState> {
        let groups = self.graph_groups();
        self.web
            .items
            .iter()
            .enumerate()
            .filter(|(_, p)| p.remembered())
            .filter_map(|(i, p)| {
                let owner = self.page_owner(i);
                let group = if count == groups.len() {
                    groups.iter().position(|g| Arc::ptr_eq(g, owner))? + 1
                } else {
                    1
                };
                let selected = self.web.active == Some(i)
                    || count == groups.len() && self.parked_pages().any(|j| i == j);
                let state = p.session_state(group, selected);
                state.valid(count).then_some(state)
            })
            .take(64)
            .collect()
    }

    pub(crate) fn remember_page(
        &mut self,
        i: usize,
        enable: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let page = self.web.items.get(i).ok_or("Page closed")?;
        if enable && !page.remembered() {
            if !page.session_state(1, false).valid(1) {
                return Err("Invalid destination");
            }
            if self.web.items.iter().filter(|p| p.remembered()).count() >= 64 {
                return Err("At most 64 saved pages");
            }
        }
        let target = enable.then(|| page.destination().to_owned());
        self.web.items[i].remembered = target;
        cx.notify();
        Ok(())
    }

    // Plan against the original list. Each remembered instance can be reused
    // once, including when several groups contain the same URL or media range.
    pub(crate) fn saved_page_plan(
        &self,
        states: &[vault::PageState],
        groups: usize,
    ) -> Vec<RestorePage> {
        let mut available = self
            .web
            .items
            .iter()
            .enumerate()
            .filter(|(_, p)| p.remembered())
            .collect::<Vec<_>>();
        let mut free = 64usize.saturating_sub(available.len());
        states
            .iter()
            .map(|state| {
                if !state.valid(groups) {
                    return RestorePage::Invalid;
                }
                if state.video_time.is_some() {
                    if !matches!(
                        self.v.local_media(&state.target),
                        Some(vault::LocalMedia::Video)
                    ) {
                        return RestorePage::Missing;
                    }
                } else if !self.workspace.web {
                    return RestorePage::Disabled;
                }
                if let Some(pos) = available.iter().position(|(_, p)| {
                    p.destination() == state.target
                        && p.video.as_ref().map(|_| p.time.fragment()) == state.video_time
                }) {
                    return RestorePage::Reuse(available.remove(pos).0);
                }
                if free == 0 {
                    return RestorePage::Limit;
                }
                free -= 1;
                RestorePage::Suspend
            })
            .collect()
    }

    pub(crate) fn restore_pages(
        &mut self,
        states: Vec<vault::PageState>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let groups = self.graph_groups();
        let expected = states.len();
        let mut reused = std::collections::BTreeSet::new();
        let mut order = Vec::new();
        let plan = self.saved_page_plan(&states, groups.len());
        for (state, action) in states.into_iter().zip(plan).take(64) {
            let i = match action {
                RestorePage::Reuse(i) => i,
                RestorePage::Suspend => {
                    let (url, video, time) = if let Some(fragment) = &state.video_time {
                        let Ok(time) = vault::MediaTime::parse(&format!("video{fragment}")) else {
                            continue;
                        };
                        (String::new(), Some(state.target.clone()), time)
                    } else {
                        (state.target.clone(), None, Default::default())
                    };
                    let page = self.make_page(url, video, time, true, Rc::new(()), w, cx);
                    self.web.items.push(page);
                    self.web.items.len() - 1
                }
                _ => continue,
            };
            let owner = &groups[state.group - 1];
            reused.insert(i);
            order.push(i);
            let p = &mut self.web.items[i];
            p.group = Arc::downgrade(owner);
            p.remembered = Some(state.target);
            p.pinned = state.pinned;
            if !state.selected {
                continue;
            }
            if Arc::ptr_eq(owner, &self.main_links[0].group) {
                if self.graph.is_none() {
                    self.leave_board();
                    self.leave_base();
                    self.web.active = Some(i);
                    self.view_focus.focus(w, cx);
                }
            } else if let Some(row) = std::iter::once(&mut self.main_links[1])
                .chain(
                    self.grid
                        .branches
                        .iter_mut()
                        .map(|(_, p)| &mut p.branch_links),
                )
                .find(|row| Arc::ptr_eq(owner, &row.group) && row.graph.is_none())
            {
                row.web = self.web.key(i);
            }
        }

        // Permute only the slots represented in this layout. A detached host,
        // peer row or reader task holds a weak key, while active uses an index.
        let active = self.current_web_key();
        for (n, &dest) in reused.iter().enumerate() {
            let from = order[n];
            if from == dest {
                continue;
            }
            self.web.items.swap(dest, from);
            if let Some(displaced) = order[n + 1..].iter_mut().find(|pos| **pos == dest) {
                *displaced = from;
            }
        }
        self.web.active = active.and_then(|key| self.web.locate(&key));
        expected - reused.len()
    }

    pub(crate) fn reopen_suspended(
        &mut self,
        state: &vault::PageState,
        remember: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if !state.valid(1) {
            return Err("Недопустимый адрес вкладки".into());
        }
        let (url, video, time) = if let Some(fragment) = &state.video_time {
            if !matches!(
                self.v.local_media(&state.target),
                Some(vault::LocalMedia::Video)
            ) {
                return Err("Видео недоступно".into());
            }
            (
                String::new(),
                Some(state.target.clone()),
                vault::MediaTime::parse(&format!("video{fragment}"))?,
            )
        } else {
            if !self.workspace.web {
                return Err("Веб-просмотр выключен".into());
            }
            (state.target.clone(), None, Default::default())
        };
        let mut page = self.make_page(url, video, time, true, Rc::new(()), w, cx);
        page.pinned = state.pinned;
        let i = self.web.items.len();
        self.web.items.push(page);
        self.select_web(i, w, cx);
        if self.web.active != Some(i) {
            self.web.items.pop();
            return Err("Не удалось выбрать вкладку".into());
        }
        if remember && let Err(message) = self.remember_page(i, true, cx) {
            self.status = message.into();
        }
        Ok(())
    }

    fn load_saved_page(
        &mut self,
        i: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let p = self.web.items.get(i).ok_or("Page closed")?;
        if !p.suspended {
            return Err("Page already opened");
        }
        if let Some(path) = &p.video {
            if !matches!(self.v.local_media(path), Some(vault::LocalMedia::Video)) {
                return Err("Video unavailable");
            }
        } else {
            if !self.workspace.web || !p.session_state(1, false).valid(1) {
                return Err("Web viewer disabled or URL invalid");
            }
            if vault::web::Filter::parse(&self.workspace.web_domains)
                .map_err(|_| "Invalid domain filter")?
                .blocks(&p.url)
            {
                return Err("Domain blocked in settings");
            }
        }
        let mut next = self.make_page(
            p.url.clone(),
            p.video.clone(),
            p.time,
            false,
            p.life.clone(),
            w,
            cx,
        );
        next.group = p.group.clone();
        next.pinned = p.pinned;
        next.remembered = p.remembered.clone();
        self.web.items[i] = next;
        cx.notify();
        Ok(())
    }

    pub(super) fn suspended_page(&self, i: usize, cx: &Context<Self>) -> Div {
        let p = &self.web.items[i];
        let key = Rc::downgrade(&p.life);
        let lang = self.appearance.language;
        let label = if p.video.is_some() {
            lang.text("Открыть видео", "Open video")
        } else {
            lang.text("Загрузить страницу", "Load page")
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .p_4()
            .child(self.glyph(Icon::Globe, 28.))
            .child(lang.text("Вкладка восстановлена", "Tab restored"))
            .child(
                div()
                    .id(("saved-target", i))
                    .w_full()
                    .max_h(px(112.))
                    .overflow_y_scroll()
                    .text_center()
                    .child(format!("{}{}", p.destination(), p.time.fragment())),
            )
            .child(
                div()
                    .id(("load-page", i))
                    .role(Role::Button)
                    .aria_label(label)
                    .cursor_pointer()
                    .rounded_md()
                    .px_3()
                    .py_2()
                    .bg(self.accent())
                    .text_color(rgb(0xffffff))
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(i) = s.web.locate(&key)
                            && let Err(message) = s.load_saved_page(i, w, cx)
                        {
                            s.status = message.into();
                            cx.notify();
                        }
                    })),
            )
    }

    pub(crate) fn page_session(
        &mut self,
        i: usize,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let p = self.web.items.get(i).ok_or("Page closed")?;
        let state = p.session_state(1, false);
        let info = json!({"target":state.target,"videoTime":state.video_time,"remembered":p.remembered(),"suspended":p.suspended});
        let token = crate::mcp_session::digest_hex(&format!("{}:{info}", p.player_id));
        let Some(op) = a.get("operation") else {
            return Ok(json!({"page":info,"token":token}));
        };
        if a["token"] != token || a["target"] != state.target || a["reviewed"] != true {
            return Err("Review the current page and supply token, exact target and reviewed=true");
        }
        tab_search::Views::guard_tabs(self, cx)?;
        match op.as_str() {
            Some("remember") => self.remember_page(i, true, cx)?,
            Some("forget") => self.remember_page(i, false, cx)?,
            Some("load") => self.load_saved_page(i, w, cx)?,
            _ => return Err("Unknown page operation"),
        }
        Ok(json!({"dispatched":true}))
    }
}
