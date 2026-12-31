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

#[derive(Clone, Copy)]
pub(crate) struct PagePlan {
    pub action: RestorePage,
    pub selected: bool,
    /// Zero-based index in the saved page list, never a live browser index.
    pub fallback: Option<usize>,
}

fn match_pages(
    states: &[vault::PageState],
    mut available: Vec<(usize, vault::PageState)>,
    mut actions: Vec<RestorePage>,
) -> Vec<PagePlan> {
    let mut free = 64usize.saturating_sub(available.len());
    // Reserve all same-group matches before borrowing a tab from another
    // group. Within the group preserve selected and pinned instances first.
    for pass in 0..4 {
        for (state, action) in states.iter().zip(&mut actions) {
            if *action != RestorePage::Suspend {
                continue;
            }
            let candidate = available.iter().position(|(_, open)| {
                open.target == state.target
                    && open.video_time == state.video_time
                    && (pass >= 3 || open.group == state.group)
                    && (pass >= 2 || open.selected == state.selected)
                    && (pass >= 1 || open.pinned == state.pinned)
            });
            if let Some(pos) = candidate {
                *action = RestorePage::Reuse(available.remove(pos).0);
            }
        }
    }
    for action in &mut actions {
        if *action == RestorePage::Suspend {
            if free == 0 {
                *action = RestorePage::Limit;
            } else {
                free -= 1;
            }
        }
    }
    let mut plan: Vec<_> = actions
        .into_iter()
        .map(|action| PagePlan {
            action,
            selected: false,
            fallback: None,
        })
        .collect();
    for (i, state) in states.iter().enumerate().filter(|(_, s)| s.selected) {
        let next = (i..states.len())
            .chain((0..i).rev())
            .find(|&j| states[j].group == state.group && plan[j].action.restorable());
        if let Some(j) = next {
            plan[j].selected = true;
            plan[i].fallback = (j != i).then_some(j);
        }
    }
    plan
}

impl RestorePage {
    pub(crate) fn restorable(self) -> bool {
        matches!(self, Self::Reuse(_) | Self::Suspend)
    }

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
    pub(crate) fn transferring(&self) -> bool {
        self.host.is_some() || self.opening || self.detach_when_ready.is_some()
    }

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
    ) -> Vec<PagePlan> {
        let owners = self.graph_groups();
        let available = self
            .web
            .items
            .iter()
            .enumerate()
            .filter(|(_, p)| p.remembered())
            .map(|(i, p)| {
                let owner = self.page_owner(i);
                let group = owners
                    .iter()
                    .position(|g| Arc::ptr_eq(g, owner))
                    .unwrap_or(0)
                    + 1;
                let selected = self.web.active == Some(i) || self.parked_pages().any(|j| i == j);
                (i, p.session_state(group, selected))
            })
            .collect();
        let actions = states
            .iter()
            .map(|state| {
                if !state.valid(groups) {
                    RestorePage::Invalid
                } else if state.video_time.is_some() {
                    if matches!(
                        self.v.local_media(&state.target),
                        Some(vault::LocalMedia::Video)
                    ) {
                        RestorePage::Suspend
                    } else {
                        RestorePage::Missing
                    }
                } else if !self.workspace.web {
                    RestorePage::Disabled
                } else {
                    RestorePage::Suspend
                }
            })
            .collect();
        match_pages(states, available, actions)
    }

    pub(crate) fn restore_pages(
        &mut self,
        states: Vec<vault::PageState>,
        plan: Vec<PagePlan>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        let groups = self.graph_groups();
        let expected = states.len();
        let mut reused = std::collections::BTreeSet::new();
        let mut order = Vec::new();
        for (state, entry) in states.into_iter().zip(plan).take(64) {
            if state.video_time.is_none() && !self.workspace.web {
                continue;
            }
            let Some(owner) = state.group.checked_sub(1).and_then(|i| groups.get(i)) else {
                continue;
            };
            let i = match entry.action {
                RestorePage::Reuse(i) => {
                    let Some(page) = self.web.items.get(i) else {
                        continue;
                    };
                    if !page.remembered()
                        || page.destination() != state.target
                        || page.video.as_ref().map(|_| page.time.fragment()) != state.video_time
                    {
                        continue;
                    }
                    i
                }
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
            reused.insert(i);
            order.push(i);
            let p = &mut self.web.items[i];
            p.group = Arc::downgrade(owner);
            p.remembered = Some(state.target);
            p.pinned = state.pinned;
            if !entry.selected {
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
            .child(if p.video.is_some() {
                lang.text("Видео ещё не загружено", "Video not loaded yet")
            } else {
                lang.text("Страница ещё не загружена", "Page not loaded yet")
            })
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
                    .tab_index(0)
                    .focus_visible(|d| d.underline())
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

    pub(crate) fn page_session_info(&self, i: usize) -> Option<(Value, String)> {
        let p = self.web.items.get(i)?;
        let state = p.session_state(1, false);
        let can_duplicate = state.valid(1)
            && match &p.video {
                Some(path) => matches!(self.v.local_media(path), Some(vault::LocalMedia::Video)),
                None => self.workspace.web,
            };
        let info = json!({"target":state.target,"videoTime":state.video_time,
            "remembered":p.remembered(),"suspended":p.suspended,"canDuplicate":can_duplicate,
            "canSplit":can_duplicate && self.graph.is_none() && p.host.is_none()
                && !p.opening && !p.fullscreen.get()});
        let token = crate::mcp_session::digest_hex(&format!(
            "{}:{:p}:{info}",
            p.player_id,
            Arc::as_ptr(self.page_owner(i))
        ));
        Some((info, token))
    }

    pub(crate) fn split_page_tab(
        &mut self,
        i: usize,
        down: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        tab_search::Views::guard_move(self, cx)?;
        if !self
            .page_session_info(i)
            .is_some_and(|(info, _)| info["canSplit"] == true)
        {
            return Err(self.appearance.language.text(
                "Эту вкладку сейчас нельзя разделить",
                "This tab cannot be split right now",
            ));
        }
        let owner = self.page_owner(i).clone();
        let source = &self.web.items[i];
        // Never replay requests or start a local player while splitting a group.
        let mut page = self.make_page(
            source.url.clone(),
            source.video.clone(),
            source.time,
            true,
            Rc::new(()),
            w,
            cx,
        );
        let target = self.new_page_group_for(owner, down, w, cx).ok_or(
            self.appearance
                .language
                .text("Не удалось разделить группу", "Could not split group"),
        )?;
        let row = if target == PaneTarget::Secondary {
            &mut self.main_links[1]
        } else {
            &mut target.pane_mut(self).ok_or("Group closed")?.branch_links
        };
        page.group = Arc::downgrade(&row.group);
        row.web = Some(Rc::downgrade(&page.life));
        self.web.items.push(page);
        cx.notify();
        Ok(())
    }

    fn duplicate_page(
        &mut self,
        i: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        tab_search::Views::guard_move(self, cx)?;
        let group = self.page_owner(i).clone();
        let original = self.web.key(i).ok_or("Page closed")?;
        let source = &self.web.items[i];
        // An address is not a browser session. Keep the new instance private
        // and suspended until the user separately chooses to load or save it.
        let mut copy = self.make_page(
            source.url.clone(),
            source.video.clone(),
            source.time,
            true,
            Rc::new(()),
            w,
            cx,
        );
        copy.group = Arc::downgrade(&group);
        let key = Rc::downgrade(&copy.life);
        let index = self.web.items.len();
        self.web.items.push(copy);
        if let Err(message) = self.place_page(index, &group, w, cx) {
            if let Some(at) = self.web.locate(&key) {
                let active = self.current_web_key();
                self.web.items.remove(at);
                self.web.active = active.and_then(|k| self.web.locate(&k));
            }
            return Err(message);
        }
        if let (Some(from), Some(anchor)) = (self.web.locate(&key), self.web.locate(&original)) {
            self.web
                .move_page(from, anchor + usize::from(from > anchor));
        }
        cx.notify();
        Ok(())
    }

    pub(crate) fn page_session_action(
        &mut self,
        i: usize,
        token: &str,
        operation: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let (info, current) = self.page_session_info(i).ok_or("Page closed")?;
        if current != token {
            return Err("Page changed. Review the current destination");
        }
        tab_search::Views::guard_tabs(self, cx)?;
        match operation {
            "remember" => self.remember_page(i, true, cx),
            "forget" => self.remember_page(i, false, cx),
            "load" => self.load_saved_page(i, w, cx),
            "duplicate" if info["canDuplicate"] == true => self.duplicate_page(i, w, cx),
            "duplicate" => Err("Page cannot be duplicated"),
            "splitRight" | "splitDown" => self.split_page_tab(i, operation == "splitDown", w, cx),
            _ => Err("Unknown page operation"),
        }
    }

    pub(crate) fn page_session(
        &mut self,
        i: usize,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let (info, token) = self.page_session_info(i).ok_or("Page closed")?;
        let Some(op) = a.get("operation") else {
            return Ok(json!({"page":info,"token":token}));
        };
        if a["token"] != token || a["target"] != info["target"] || a["reviewed"] != true {
            return Err("Review the current page and supply token, exact target and reviewed=true");
        }
        self.page_session_action(
            i,
            &token,
            op.as_str().ok_or("Unknown page operation")?,
            w,
            cx,
        )?;
        Ok(json!({"dispatched":true}))
    }
}

#[cfg(test)]
mod page_plan_tests {
    use super::*;

    fn page(group: usize, selected: bool, pinned: bool) -> vault::PageState {
        vault::PageState {
            group,
            selected,
            pinned,
            target: "https://example.invalid/".into(),
            video_time: None,
        }
    }

    #[test]
    fn reserve_duplicate_instances_before_cross_group_reuse() {
        let saved = [
            page(1, false, false),
            page(2, false, true),
            page(2, true, false),
        ];
        let live = vec![
            (3, saved[2].clone()),
            (5, saved[1].clone()),
            (6, page(3, false, false)),
        ];
        let plan = match_pages(&saved, live, vec![RestorePage::Suspend; 3]);
        assert!(plan[0].action == RestorePage::Reuse(6));
        assert!(plan[1].action == RestorePage::Reuse(5));
        assert!(plan[2].action == RestorePage::Reuse(3));
        assert!(plan[2].selected);
    }

    #[test]
    fn unavailable_selection_falls_back_within_its_group_at_capacity() {
        let mut saved = [
            page(1, false, false),
            page(1, true, false),
            page(2, true, false),
            page(1, false, false),
            page(3, true, false),
        ];
        saved[1].target = "gone.mp4".into();
        saved[1].video_time = Some("#t=1".into());
        saved[2].target = "https://second.invalid/".into();
        saved[4].target = "https://third.invalid/".into();
        let live = (0..64).map(|i| (i, page(1, false, false))).collect();
        let mut actions = vec![RestorePage::Suspend; 5];
        actions[1] = RestorePage::Missing;
        let plan = match_pages(&saved, live, actions);
        assert_eq!(plan[1].fallback, Some(3));
        assert!(plan[3].selected && !plan[0].selected);
        assert!(plan[2].action == RestorePage::Limit && plan[2].fallback.is_none());
        assert!(plan[4].action == RestorePage::Limit && !plan[4].selected);
    }
}
