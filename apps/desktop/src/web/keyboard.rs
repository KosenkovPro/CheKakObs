use super::*;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Bindings {
    last: Option<BTreeMap<String, Vec<String>>>,
    keys: Rc<RefCell<BTreeSet<String>>>,
    dock: Rc<RefCell<BTreeSet<String>>>,
    free_f11: Rc<Cell<bool>>,
}

fn navigation(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::Cycle(_)
            | Cmd::TabNumber(_)
            | Cmd::Split(_)
            | Cmd::ToggleGroupZoom
            | Cmd::NextGroup
            | Cmd::PreviousGroup
            | Cmd::FocusGroup(_)
            | Cmd::SwitchGroup
            | Cmd::Quick
            | Cmd::FindTabs
            | Cmd::RecentTabs
    )
}

impl Bindings {
    fn refresh(&mut self, workspace: &vault::Workspace) {
        if self.last.as_ref() == Some(&workspace.hotkeys) {
            return;
        }
        let mut keys = self.keys.borrow_mut();
        keys.clear();
        let mut dock = self.dock.borrow_mut();
        dock.clear();
        for entry in hotkeys::COMMANDS {
            let cmd = entry.action();
            if !navigation(&cmd)
                && page_shortcut(&cmd).is_none()
                && !matches!(cmd, Cmd::Close | Cmd::CloseWindow)
            {
                continue;
            }
            for key in entry.keys(workspace) {
                match hotkeys::resolve(workspace, key) {
                    Some(
                        Cmd::Pin
                        | Cmd::GoBack
                        | Cmd::GoForward
                        | Cmd::Quick
                        | Cmd::FindTabs
                        | Cmd::RecentTabs,
                    ) => {
                        keys.insert(key.to_owned());
                        dock.insert(key.to_owned());
                    }
                    Some(Cmd::Close | Cmd::CloseWindow) => {
                        dock.insert(key.to_owned());
                    }
                    Some(cmd) if navigation(&cmd) => {
                        keys.insert(key.to_owned());
                    }
                    _ => {}
                }
            }
        }
        self.last = Some(workspace.hotkeys.clone());
    }
}

impl Desk {
    pub(crate) fn sync_web_shortcuts(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.web.items.is_empty() {
            return;
        }
        self.web.shortcuts.refresh(&self.workspace);
        self.web
            .shortcuts
            .free_f11
            .set(self.resolve_shortcut("F11").is_none());
        let visible = !self.web_obscured()
            && self.graph.is_none()
            && self.review.is_none()
            && self.move_progress.is_none();
        let displayed: Vec<_> = self.parked_pages().chain(self.web.active).collect();
        for (i, page) in self.web.items.iter_mut().enumerate() {
            let owner = w.window_handle();
            let enabled = if page.text.is_some() || page.opening {
                None
            } else {
                page.host
                    .or_else(|| (visible && displayed.contains(&i)).then_some(owner))
            };
            if let Some(flag) = &page.shortcuts {
                flag.set(enabled);
                continue;
            }
            let Some(browser) = &page.browser else {
                continue;
            };
            let flag = Rc::new(Cell::new(enabled));
            page.shortcuts = Some(flag.clone());
            let keys = self.web.shortcuts.keys.clone();
            let dock = self.web.shortcuts.dock.clone();
            let video = page.video.is_some();
            let free_f11 = self.web.shortcuts.free_f11.clone();
            let fullscreen = page.fullscreen.clone();
            let (send, receive) = async_channel::bounded::<(AnyWindowHandle, String)>(8);
            // WebView2 waits synchronously for Handled. Never re-enter GPUI,
            // switch windows or destroy a controller from this callback.
            if let Err(e) = browser.tab_shortcuts(move |key, repeat| {
                let Some(host) = flag.get() else { return false };
                let allowed = if host == owner { &keys } else { &dock };
                let screen_key = video
                    && host != owner
                    && ((key == "F11" && free_f11.get()) || (key == "Escape" && fullscreen.get()));
                if !screen_key && !allowed.borrow().contains(&key) {
                    return false;
                }
                repeat || send.try_send((host, key)).is_ok()
            }) {
                page.message = format!("Не удалось подключить сочетания клавиш · {e}");
                continue;
            }
            let life = Rc::downgrade(&page.life);
            cx.spawn(async move |desk, cx| {
                while let Ok((host, key)) = receive.recv().await {
                    if host != owner
                        && !host
                            .update(cx, |_, child, _| child.is_window_active())
                            .unwrap_or(false)
                    {
                        continue;
                    }
                    if owner
                        .update(cx, |_, w, cx| {
                            let _ = desk.update(cx, |d, cx| {
                                let Some(i) = d.web.locate(&life) else { return };
                                if host != owner
                                    && d.web.items[i].host == Some(host)
                                    && d.web.items[i].video.is_some()
                                    && (key == "Escape"
                                        || (key == "F11" && d.resolve_shortcut("F11").is_none()))
                                {
                                    let enable = key == "F11" && !d.web.items[i].fullscreen.get();
                                    d.video_fullscreen(i, enable, w, cx);
                                    return;
                                }
                                if host != owner {
                                    if d.web.items[i].host == Some(host)
                                        && !d.web.items[i].opening
                                        && d.web.items[i].text.is_none()
                                        && let Some(cmd) = hotkeys::resolve(&d.workspace, &key)
                                    {
                                        if matches!(cmd, Cmd::Quick) {
                                            d.quick_from_window(w, cx);
                                        } else if matches!(cmd, Cmd::FindTabs | Cmd::RecentTabs) {
                                            d.show_window_tabs(cmd, host, w, cx);
                                        } else if matches!(cmd, Cmd::CloseWindow) {
                                            d.finish_web_window(i, false, w, cx);
                                        } else if matches!(cmd, Cmd::Close) {
                                            d.dock_web(i, w, cx);
                                        } else if let Some(op) = page_shortcut(&cmd) {
                                            d.page_op(i, op, w, cx);
                                        }
                                    }
                                    return;
                                }
                                if !w.is_window_active()
                                    || d.web_obscured()
                                    || d.graph.is_some()
                                    || d.review.is_some()
                                    || d.move_progress.is_some()
                                    || d.web.items[i].host.is_some()
                                    || d.web.items[i].opening
                                    || d.web.items[i].text.is_some()
                                {
                                    return;
                                }
                                let Some(cmd) = hotkeys::resolve(&d.workspace, &key) else {
                                    return;
                                };
                                if d.web.active != Some(i)
                                    && !d.parked_pages().any(|page| page == i)
                                {
                                    return;
                                }
                                if let Some(op) = page_shortcut(&cmd) {
                                    d.page_op(i, op, w, cx);
                                    return;
                                }
                                if !navigation(&cmd) {
                                    return;
                                }
                                if d.web.active != Some(i) {
                                    d.focus_web_tab(i, w, cx);
                                }
                                if d.web.active == Some(i) && d.enabled(&cmd) {
                                    d.action(cmd, w, cx);
                                }
                            });
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
    }
}
