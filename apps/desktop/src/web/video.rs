//! Local player. Neither HTML nor the virtual URL contains a vault path.
use std::{
    cell::Cell,
    fs::File,
    io::{Read, Seek, SeekFrom},
    rc::Rc,
    sync::{Arc, Mutex},
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, take_pwstr};
use windows::{
    Win32::UI::Shell::SHCreateMemStream,
    core::{HSTRING, PWSTR, Result},
};

const URL: &str = "https://chekakobs-video.invalid/stream";
pub(super) const HTML: &str = r#"<!doctype html><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; media-src https://chekakobs-video.invalid; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<style>body{margin:0;background:#111}video{display:block;width:100vw;height:100vh}</style>
<video controls playsinline preload="metadata" controlslist="nodownload noremoteplayback" disablepictureinpicture src="https://chekakobs-video.invalid/stream"></video>"#;
const CHUNK: u64 = 2 * 1024 * 1024;
#[derive(Clone, Copy, Default)]
pub(super) struct TrackHints {
    pub(super) audio: Option<bool>,
    pub(super) duration: Option<u64>,
    pub(super) fps: Option<f64>,
}

pub(super) struct Source {
    pub(super) hints: TrackHints,
    file: Arc<Mutex<File>>,
    pub(super) time: vault::MediaTime,
    pub(super) playback: Option<vault::VideoPlayback>,
    bg: gpui::BackgroundExecutor,
    ui: gpui::ForegroundExecutor,
    pending: Rc<Cell<usize>>,
    total: u64,
    mime: &'static str,
}

pub(super) struct Prepared {
    hints: TrackHints,
    file: File,
    total: u64,
    mime: &'static str,
    pub(super) profile: std::path::PathBuf,
}
impl Prepared {
    pub(super) fn open(v: &vault::Vault, path: &str) -> std::result::Result<Self, String> {
        let (mut file, mime) = v.open_video_track(path)?;
        let total = file.metadata().map_err(|e| e.to_string())?.len();
        if total == 0 {
            return Err("Пустой видеофайл".into());
        }
        // The WebView2 media element may not expose audioTracks. Read
        // bounded hints on the preparation worker using the same open file.
        let geometry = vault::VideoGeometry::from_file(&mut file, mime);
        let hints = TrackHints {
            audio: geometry.as_ref().and_then(|g| g.has_audio),
            fps: geometry.and_then(|g| g.fps),
            duration: vault::VideoGeometry::duration_ms(&mut file, mime),
        };
        file.rewind().map_err(|e| e.to_string())?;
        Ok(Self {
            hints,
            file,
            total,
            mime,
            profile: v.video_profile()?,
        })
    }
    pub(super) fn attach(
        self,
        time: vault::MediaTime,
        playback: Option<vault::VideoPlayback>,
        cx: &gpui::App,
    ) -> Source {
        Source {
            hints: self.hints,
            time,
            playback,
            file: Arc::new(Mutex::new(self.file)),
            total: self.total,
            mime: self.mime,
            bg: cx.background_executor().clone(),
            ui: cx.foreground_executor().clone(),
            pending: Rc::default(),
        }
    }
}
impl Source {
    fn range(&self, header: &str) -> Option<(u64, u64)> {
        if header.is_empty() {
            return Some((0, self.total.min(CHUNK)));
        }
        let (start, end) = header.trim().strip_prefix("bytes=")?.split_once('-')?;
        if start.is_empty() {
            let size = end.parse::<u64>().ok()?.min(self.total);
            return (size > 0 && size <= CHUNK).then_some((self.total - size, self.total));
        }
        let start = start.parse::<u64>().ok()?;
        let limit = if end.is_empty() {
            self.total
        } else {
            end.parse::<u64>().ok()?.saturating_add(1).min(self.total)
        };
        (start < limit).then_some((start, limit.min(start.saturating_add(CHUNK))))
    }

    pub(super) fn respond(
        &self,
        env: &ICoreWebView2Environment,
        args: &ICoreWebView2WebResourceRequestedEventArgs,
    ) -> Result<()> {
        // SAFETY: all COM calls stay on the controller apartment. SHCreateMemStream
        // copies the bounded buffer before the foreground task completes.
        unsafe {
            let error = |status, reason: &str, headers: &str| {
                let response = env.CreateWebResourceResponse(
                    None,
                    status,
                    &HSTRING::from(reason),
                    &HSTRING::from(headers),
                )?;
                args.SetResponse(&response)
            };
            // Fail closed even when reading the request or the file fails.
            error(403, "Forbidden", "Cache-Control: no-store")?;
            let request = args.Request()?;
            let mut raw = PWSTR::null();
            request.Uri(&mut raw)?;
            if take_pwstr(raw).split('#').next() != Some(URL) {
                return Ok(());
            }
            let mut kind = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
            args.ResourceContext(&mut kind)?;
            if kind != COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA {
                return Ok(());
            }
            request.Method(&mut raw)?;
            if take_pwstr(raw) != "GET" {
                return Ok(());
            }
            let mut value = PWSTR::null();
            let header = if request
                .Headers()?
                .GetHeader(&HSTRING::from("Range"), &mut value)
                .is_ok()
                && !value.is_null()
            {
                take_pwstr(value)
            } else {
                String::new()
            };
            let Some((start, end)) = self.range(&header) else {
                return error(
                    416,
                    "Range Not Satisfiable",
                    &format!("Content-Range: bytes */{}", self.total),
                );
            };
            if self.pending.get() >= 8 {
                return error(503, "Busy", "Cache-Control: no-store");
            }
            let done = Completion(args.GetDeferral()?, self.pending.clone());
            self.pending.set(self.pending.get() + 1);
            let file = self.file.clone();
            let job = self.bg.spawn(async move {
                let mut bytes = vec![0; (end - start) as usize];
                let mut file = file.lock().ok()?;
                file.seek(SeekFrom::Start(start)).ok()?;
                file.read_exact(&mut bytes).ok()?;
                Some(bytes)
            });
            let env = env.clone();
            let args = args.clone();
            let mime = self.mime;
            let total = self.total;
            let response = Response {
                args,
                env,
                start,
                end,
                total,
                mime,
                partial: !header.is_empty() || end != total,
            };
            self.ui
                .spawn(async move {
                    let _done = done;
                    let data = job.await;
                    let _ = response.send(data.as_deref());
                })
                .detach();
            Ok(())
        }
    }
}

// This guard and all WebView2 interfaces stay on the controller's STA.
struct Completion(ICoreWebView2Deferral, Rc<Cell<usize>>);
impl Drop for Completion {
    fn drop(&mut self) {
        self.1.set(self.1.get().saturating_sub(1));
        unsafe {
            let _ = self.0.Complete();
        }
    }
}

struct Response {
    args: ICoreWebView2WebResourceRequestedEventArgs,
    env: ICoreWebView2Environment,
    start: u64,
    end: u64,
    total: u64,
    mime: &'static str,
    partial: bool,
}
impl Response {
    fn send(self, bytes: Option<&[u8]>) -> Result<()> {
        let Self {
            args,
            env,
            start,
            end,
            total,
            mime,
            partial,
        } = self;
        // SAFETY: this method runs only on the controller apartment and the
        // stream owns its copy of the bounded slice.
        unsafe {
            let Some(stream) = bytes.and_then(|b| SHCreateMemStream(Some(b))) else {
                let response = env.CreateWebResourceResponse(
                    None,
                    500,
                    &HSTRING::from("Read Error"),
                    &HSTRING::from("Cache-Control: no-store"),
                )?;
                return args.SetResponse(&response);
            };
            let mut headers = format!(
                "Content-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff",
                end - start
            );
            let (status, reason) = if partial {
                headers.push_str(&format!(
                    "\r\nContent-Range: bytes {start}-{}/{total}",
                    end - 1
                ));
                (206, "Partial Content")
            } else {
                (200, "OK")
            };
            let response = env.CreateWebResourceResponse(
                &stream,
                status,
                &HSTRING::from(reason),
                &HSTRING::from(headers),
            )?;
            args.SetResponse(&response)
        }
    }
}
