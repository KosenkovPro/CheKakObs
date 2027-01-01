//! Local players only. No command targets a URL or accepts script source.
use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use std::sync::mpsc::SyncSender;

#[derive(Clone, Copy)]
pub(super) enum Action {
    Inspect,
    #[cfg(windows)]
    Control(super::controls::Op),
    CopyTime,
    Play,
    Pause,
    Restart,
    Seek(u64),
    Percent(u8),
    Jump {
        forward: bool,
    },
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
            ("speedPercent", "speed"),
        ] {
            if a.get(key).is_some() != (operation == op) {
                return Err("Wrong arguments for video operation");
            }
        }
        if a.get("percent").is_some() != matches!(operation, "volume" | "seekPercent") {
            return Err("Wrong arguments for video operation");
        }
        Ok(match operation {
            "seekPercent" => Self::Percent(
                a["percent"]
                    .as_u64()
                    .filter(|n| *n <= 100)
                    .ok_or("Invalid video percentage")? as u8,
            ),
            "copyTime" | "copyTimeUri" => Self::CopyTime,
            "play" => Self::Play,
            "pause" => Self::Pause,
            "restart" => Self::Restart,
            "back10" => Self::Jump { forward: false },
            "forward10" => Self::Jump { forward: true },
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
// Attach the same identity and source interval to asynchronous WebView2
// replies and immediate portable replies. Capture before dispatch.
#[derive(Clone, Copy)]
struct VideoContext {
    player: u64,
    location: &'static str,
    visible: bool,
    engine_failed: bool,
    time: vault::MediaTime,
}

impl VideoContext {
    fn new(page: &Page, location: &'static str, visible: bool) -> Self {
        Self {
            player: page.player_id,
            location,
            visible,
            engine_failed: page.engine_failed,
            time: page.time,
        }
    }

    fn attach(self, mut state: Value) -> Value {
        if state.is_object() {
            let (start, end) = self.time.milliseconds();
            state["player"] = json!(self.player.to_string());
            state["location"] = json!(self.location);
            state["visible"] = json!(self.visible);
            state["engineFailed"] = json!(self.engine_failed);
            state["explicitTime"] = json!(self.time.is_explicit());
            state["startMs"] = json!(start);
            state["endMs"] = json!(end);
            if state.get("webViewError").is_none() {
                state["webViewError"] = Value::Null;
            }
        }
        state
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
                let shown =
                    detached || (!self.web_obscured() && self.displayed_pages().any(|j| j == i));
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
            .filter(|(p, _, _)| p.is_video())
    }

    fn video_source(
        &self,
        path: &str,
        player: &Value,
    ) -> Result<(&Page, &'static str, bool), &'static str> {
        // IDs travel as canonical decimal strings, including in embed records.
        // Never fall back to another copy of the same file.
        let id = player
            .as_str()
            .filter(|s| !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or("Invalid video player ID")?;
        self.video_sources()
            .find(|(page, _, _)| page.player_id == id && page.video.as_deref() == Some(path))
            .ok_or("Video player changed. Refresh desktop_videos.")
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
        let items = rows.into_iter().skip(offset).take(limit).map(|(page,location,visible)|{
            let (start,end)=page.time.milliseconds();
            let state = VideoContext::new(page, location, visible).attach(page.video_snapshot());
            let duration = state["durationMs"].as_u64();
            let timeline_end = super::controls::timeline_end((start, end), duration);
            let failed = page.failed || !state["error"].is_null();
            let message = if page.failed || state.is_null() {
                page.message.as_str()
            } else {
                state["message"].as_str().unwrap_or_default()
            };
            json!({"player":page.player_id.to_string(),"path":page.video,"location":location,"visible":visible,"fullscreen":page.host.is_some() && page.fullscreen.get(),
                "backend":page.portable.as_ref().map_or(if page.suspended{"suspended"}else{"webview2"},|p|p.backend()),
                "audioBackend":state["audioBackend"],
                "audioOutputActive":state["audioOutputActive"],
                "audioStatus":state["audioStatus"],
                "hasAudioTrack":state["hasAudioTrack"],
                "sourceFps":state["sourceFps"],"lastSeekMs":state["lastSeekMs"],
                "webViewError":state["webViewError"],"engineFailed":page.engine_failed,
                "explicitTime":page.time.is_explicit(),"startMs":start,"endMs":end,"durationMs":duration,"timelineEndMs":timeline_end,
                "message":message,"failed":failed,"state":state})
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
        expired: impl Fn() -> bool + 'static,
        cx: &mut Context<Desk>,
    ) -> Result<(), &'static str> {
        let path = a["path"].as_str().ok_or("Missing video path")?;
        let (page, location, visible) = self.video_source(path, &a["player"])?;
        let context = VideoContext::new(page, location, visible);
        let action = Action::parse(name, a, page.time)?;
        if !visible && !matches!(action, Action::Inspect | Action::Pause) {
            return Err("Reveal this video before controlling playback");
        }
        let id = page.player_id;
        if matches!(action, Action::CopyTime) {
            return self.copy_video_timestamp(
                id,
                a["operation"] == "copyTimeUri",
                Some(reply),
                expired,
                cx,
            );
        }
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
            let _ = reply.try_send(Ok(context.attach(response)));
            return Ok(());
        }
        #[cfg(windows)]
        if let Some(browser) = &page.browser {
            browser
                .local_video(action, page.time, move |result| {
                    let _ = reply.try_send(result.map(|state| context.attach(state)));
                })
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
        let (page, location, _) = self.video_source(path, &a["player"])?;
        if name == "desktop_video_link" {
            let position = a["positionMs"].as_u64().ok_or("Missing positionMs")?;
            if !super::controls::contains_position(
                page.time.milliseconds(),
                page.video_duration(),
                position,
            ) {
                return Err("Outside video duration or segment");
            }
            let link = self
                .v
                .clipboard_video_time(path, position, self.workspace.links.markdown)
                .map_err(|_| "Timestamp link unavailable")?;
            return Ok(
                json!({"link":link, "uri":self.v.media_time_uri(path, position).ok(),
                "segmentUri":self.v.media_segment_uri(path, page.time).ok()}),
            );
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

impl Desk {
    fn write_video_timestamp(
        &self,
        id: u64,
        at: u64,
        uri: bool,
        expired: &dyn Fn() -> bool,
        cx: &mut App,
    ) -> Reply {
        let (page, _, _) = self
            .video_sources()
            .find(|(p, _, shown)| p.player_id == id && *shown)
            .ok_or("Video closed or hidden")?;
        let path = page.video.as_deref().ok_or("Video closed")?;
        if !super::controls::contains_position(page.time.milliseconds(), page.video_duration(), at)
        {
            return Err("Outside video duration or segment");
        }
        let link = if uri {
            self.v.media_time_uri(path, at)
        } else {
            self.v
                .clipboard_video_time(path, at, self.workspace.links.markdown)
        }
        .map_err(|_| "Timestamp link unavailable")?;
        if expired() {
            return Err("Video request expired");
        }
        cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
        Ok(json!({"copied":true, "link":link, "positionMs":at}))
    }

    fn copy_video_timestamp(
        &self,
        id: u64,
        uri: bool,
        reply: Option<SyncSender<Reply>>,
        expired: impl Fn() -> bool + 'static,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let (page, _, _) = self
            .video_sources()
            .find(|(p, _, shown)| p.player_id == id && *shown)
            .ok_or("Video closed or hidden")?;
        if let Some(player) = &page.portable {
            let at = player.timestamp().ok_or("Wait for the requested frame")?;
            let result = self.write_video_timestamp(id, at, uri, &expired, cx)?;
            if let Some(reply) = reply {
                let _ = reply.try_send(Ok(result));
            }
            return Ok(());
        }
        #[cfg(windows)]
        if let Some(browser) = &page.browser {
            let (tx, rx) = async_channel::bounded(1);
            browser
                .local_video(Action::CopyTime, page.time, move |state| {
                    let _ = tx.try_send(state);
                })
                .map_err(|_| "Local playback unavailable")?;
            let vault = Arc::downgrade(&self.v);
            cx.spawn(async move |desk, cx| {
                let state = rx.recv().await.unwrap_or(Err("Video closed"));
                let result = desk
                    .update(cx, |desk, cx| {
                        let result = state.and_then(|s| {
                            if expired() || !vault.ptr_eq(&Arc::downgrade(&desk.v)) {
                                return Err("Video request expired");
                            }
                            let at = s["timestampMs"]
                                .as_u64()
                                .ok_or("Wait for the requested frame")?;
                            desk.write_video_timestamp(id, at, uri, &expired, cx)
                        });
                        if reply.is_none() {
                            desk.status = if result.is_ok() {
                                "Ссылка на текущий кадр скопирована"
                            } else {
                                "Не удалось скопировать ссылку на кадр"
                            }
                            .into();
                            cx.notify();
                        }
                        result
                    })
                    .unwrap_or(Err("Workspace closed"));
                if let Some(reply) = reply {
                    let _ = reply.try_send(result);
                }
            })
            .detach();
            return Ok(());
        }
        Err("Video not ready")
    }
}

impl Page {
    pub(super) fn timestamp_button(
        &self,
        desk: WeakEntity<Desk>,
        lang: vault::UiLanguage,
    ) -> Option<impl IntoElement + use<>> {
        if self.video.is_none() || (self.browser.is_none() && self.portable.is_none()) {
            return None;
        }
        let player = self.player_id;
        Some(
            div()
                .id(("copy-video-time", player as usize))
                .flex_none()
                .cursor_pointer()
                .rounded_md()
                .px_2()
                .py_1()
                .hover(|d| d.bg(rgba(0x88888835)))
                .child(lang.text("Ссылка на время", "Copy timestamp link"))
                .tooltip(|w, cx| {
                    gpui_component::tooltip::Tooltip::new("Shift + Click · CheKakObs URI")
                        .build(w, cx)
                })
                .on_click(move |event, _, cx| {
                    let uri = event.modifiers().shift;
                    cx.stop_propagation();
                    let _ = desk.update(cx, |s, cx| {
                        let start = std::time::Instant::now();
                        if s.copy_video_timestamp(
                            player,
                            uri,
                            None,
                            move || start.elapsed().as_secs() >= 5,
                            cx,
                        )
                        .is_err()
                        {
                            s.status = lang
                                .text("Дождитесь загрузки кадра", "Wait for the requested frame")
                                .into();
                            cx.notify();
                        }
                    });
                }),
        )
    }
}
