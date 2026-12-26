//! Local players only. No command targets a URL or accepts script source.
use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use std::sync::mpsc::SyncSender;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Inspect,
    Play,
    Pause,
    Restart,
    Seek(u64),
    Volume(u32),
    Speed(u32),
    Mute(bool),
}

impl Action {
    fn parse(name: &str, a: &Value, time: vault::MediaTime) -> Result<Self, &'static str> {
        if name == "desktop_video" {
            return Ok(Self::Inspect);
        }
        let operation = a["operation"].as_str().ok_or("Missing operation")?;
        for (key, op) in [
            ("positionMs", "seek"),
            ("muted", "mute"),
            ("percent", "volume"),
            ("speedPercent", "speed"),
        ] {
            if a.get(key).is_some() != (operation == op) {
                return Err("Wrong arguments for video operation");
            }
        }
        Ok(match operation {
            "play" => Self::Play,
            "pause" => Self::Pause,
            "restart" => Self::Restart,
            "seek" => {
                let at = a["positionMs"].as_u64().ok_or("Missing positionMs")?;
                let (start, end) = time.milliseconds();
                if at < start || end.is_some_and(|stop| at >= stop) {
                    return Err("Seek outside video segment");
                }
                Self::Seek(at)
            }
            "speed" => Self::Speed(
                a["speedPercent"]
                    .as_u64()
                    .filter(|n| matches!(n, 50 | 75 | 100 | 125 | 150 | 175 | 200))
                    .ok_or("Unsupported speed")? as u32,
            ),
            "volume" => Self::Volume(
                a["percent"]
                    .as_u64()
                    .filter(|n| *n <= 100)
                    .ok_or("Invalid volume")? as u32,
            ),
            "mute" => Self::Mute(a["muted"].as_bool().ok_or("Missing muted")?),
            _ => return Err("Unknown video operation"),
        })
    }
}
impl Desk {
    fn video_sources(&self) -> impl Iterator<Item = (&Page, &'static str, bool)> {
        self.web
            .items
            .iter()
            .enumerate()
            .map(|(i, page)| {
                let detached = page.host.is_some();
                let shown = detached
                    || (!self.web_obscured()
                        && self.graph.is_none()
                        && (self.web.active == Some(i) || self.parked_pages().any(|j| j == i)));
                (
                    page,
                    if detached { "window" } else { "tab" },
                    shown && page.presented.get(),
                )
            })
            .chain(
                self.web
                    .inline
                    .iter()
                    .map(|p| (&p.page, "embed", p.shown.get() && !self.web_obscured())),
            )
            .chain(
                self.web
                    .windows
                    .values()
                    .map(|p| (&p.page, "windowEmbed", p.shown.get())),
            )
            .filter(|(p, _, _)| p.video.is_some())
    }

    pub(crate) fn mcp_videos(&self, a: &Value, offset: usize, limit: usize) -> Reply {
        let mut rows = self
            .video_sources()
            .filter(|(p, _, _)| {
                a.get("path")
                    .is_none_or(|path| path.as_str() == p.video.as_deref())
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|(p, _, _)| p.player_id);
        let total = rows.len();
        let items=rows.into_iter().skip(offset).take(limit).map(|(page,location,visible)|{
            let (start,end)=page.time.milliseconds();
            json!({"player":page.player_id.to_string(),"path":page.video,"location":location,"visible":visible,"fullscreen":page.host.is_some() && page.fullscreen.get(),
                "backend":if page.portable.is_some(){"ffmpeg"}else{"webview2"},
                "startMs":start,"endMs":end,"message":page.message,"failed":page.failed})
        }).collect::<Vec<_>>();
        Ok(
            json!({"items":items,"total":total,"nextOffset":(offset+limit<total).then_some(offset+limit)}),
        )
    }

    pub(crate) fn mcp_video(
        &mut self,
        name: &str,
        a: &Value,
        reply: SyncSender<Reply>,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        let path = a["path"].as_str().ok_or("Missing video path")?;
        let (page, _, visible) = self
            .video_sources()
            .find(|(p, _, _)| {
                p.video.as_deref() == Some(path) && a["player"] == p.player_id.to_string()
            })
            .ok_or("Video player changed. Refresh desktop_videos.")?;
        let action = Action::parse(name, a, page.time)?;
        if !visible && !matches!(action, Action::Inspect | Action::Pause) {
            return Err("Reveal this video before controlling playback");
        }
        let id = page.player_id;
        let page = self
            .web
            .items
            .iter_mut()
            .chain(self.web.inline.iter_mut().map(|p| &mut p.page))
            .chain(self.web.windows.values_mut().map(|p| &mut p.page))
            .find(|p| p.player_id == id)
            .ok_or("Video closed")?;
        if let Some(player) = &mut page.portable {
            let response = player.mcp(action, &self.v, path, page.time)?;
            if !matches!(action, Action::Inspect) {
                cx.notify();
            }
            let _ = reply.try_send(Ok(response));
            return Ok(());
        }
        #[cfg(windows)]
        if let Some(browser) = &page.browser {
            browser
                .local_video(action, page.time, reply)
                .map_err(|_| "Local playback unavailable")?;
            return Ok(());
        }
        Err("Video not ready. Check desktop_videos.")
    }
}

impl Desk {
    pub(crate) fn mcp_video_action(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        let path = a["path"].as_str().ok_or("Missing video path")?;
        let (page, location, _) = self
            .video_sources()
            .find(|(p, _, _)| {
                p.video.as_deref() == Some(path) && a["player"] == p.player_id.to_string()
            })
            .ok_or("Video player changed. Refresh desktop_videos.")?;
        if name == "desktop_video_link" {
            let position = a["positionMs"].as_u64().ok_or("Missing positionMs")?;
            let (start, end) = page.time.milliseconds();
            if position < start || end.is_some_and(|limit| position >= limit) {
                return Err("Outside video segment");
            }
            let link = self
                .v
                .clipboard_video_time(path, position, self.workspace.links.markdown)
                .map_err(|_| "Timestamp link unavailable")?;
            return Ok(json!({"link":link}));
        }
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || page.opening
            || page.detach_when_ready.is_some()
        {
            return Err("Finish current operation before moving or closing video");
        }
        let op = a["operation"].as_str().ok_or("Specify operation")?;
        let id = page.player_id;
        let host = page.host;
        let ready = page.browser.is_some() || page.portable.is_some();
        if matches!(location, "embed" | "windowEmbed") {
            if !matches!(op, "expand" | "close") || !self.control_embed(id, op == "expand", w, cx) {
                return Err("Embed action unavailable");
            }
        } else {
            let i = self
                .web
                .items
                .iter()
                .position(|p| p.player_id == id)
                .ok_or("Video closed")?;
            match op {
                "focus" => {
                    if let Some(h) = host {
                        h.update(cx, |_, window, _| window.activate_window())
                            .map_err(|_| "Window closed")?;
                    } else {
                        w.activate_window();
                        self.focus_web_tab(i, w, cx);
                    }
                }
                "fullscreen" if ready => self.video_fullscreen(i, true, w, cx),
                "exitFullscreen" if host.is_some() => self.video_fullscreen(i, false, w, cx),
                "detach" if host.is_none() && ready => self.detach_page(i, w, cx),
                "dock" if host.is_some() => self.dock_web(i, w, cx),
                "close" => self.page_op(i, Op::Close, w, cx),
                _ => return Err("Video window action unavailable"),
            }
        }
        Ok(json!({"dispatched":true}))
    }
}
