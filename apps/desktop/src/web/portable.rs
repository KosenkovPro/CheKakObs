//! GPUI local video. The only input protocol is an inherited, seekable file handle.
use super::*;
use crate::recorder::VideoSound;
use std::{
    cell::Cell,
    fs::File,
    io::Read,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

const WIDTH: u32 = 960;
const HEIGHT: u32 = 540;
const FPS: u64 = 24;
const FRAME: usize = WIDTH as usize * HEIGHT as usize * 4;

fn executable() -> vault::Result<PathBuf> {
    if let Some(path) = std::env::var_os("CK_FFMPEG").map(PathBuf::from) {
        if path.is_absolute() && path.is_file() {
            return Ok(path);
        }
        return Err("CK_FFMPEG должен указывать на исполняемый файл по абсолютному пути".into());
    }
    [
        "/usr/bin/ffmpeg",
        "/opt/homebrew/bin/ffmpeg",
        "/usr/local/bin/ffmpeg",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_absolute() && p.is_file())
    .ok_or_else(|| "Для просмотра установите FFmpeg с поддержкой fd или задайте CK_FFMPEG".into())
}
struct Decoder(Child);
impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn decoder(
    file: File,
    mime: &str,
    at: u64,
    end: Option<u64>,
    audio: Option<u32>,
    speed: u32,
) -> vault::Result<(Decoder, std::process::ChildStdout)> {
    let container = match mime {
        "video/mp4" | "video/quicktime" | "video/3gpp" => "mov",
        "video/webm" | "video/x-matroska" => "matroska",
        "video/ogg" => "ogg",
        _ => return Err("Неподдерживаемый контейнер".into()),
    };
    let mut cmd = Command::new(executable()?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let stamp = |n: u64| format!("{}.{:03}", n / 1000, n % 1000);
    cmd.env_remove("FFREPORT").args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-threads",
        "2",
        "-protocol_whitelist",
        "fd",
        "-f",
        container,
    ]);
    if at > 0 {
        cmd.arg("-ss").arg(stamp(at));
    }
    // Bound the input in source time, before the audio tempo filter.
    if let Some(end) = end {
        cmd.arg("-t").arg(stamp(end.saturating_sub(at)));
    }
    cmd.args(["-i", "fd:", "-sn", "-dn", "-map_metadata", "-1"]);
    if let Some(rate) = audio {
        let mut filter = "aresample=async=1:first_pts=0".to_owned();
        if speed != 100 {
            filter.push_str(&format!(",atempo={:.2}", speed as f64 / 100.));
        }
        cmd.args(["-map", "0:a:0", "-vn", "-ac", "2", "-ar"])
            .arg(rate.to_string())
            .args(["-af", &filter, "-f", "s16le"]);
    } else {
        // Consume FPS frames per real second. Sample the source timeline
        // at the reciprocal rate to keep sound and timestamps in sync.
        let source_fps = FPS * 100;
        cmd.args(["-map","0:V:0","-an","-vf"]).arg(format!(
            "fps={source_fps}/{speed}:start_time=0,scale={WIDTH}:{HEIGHT}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={WIDTH}:{HEIGHT}:(ow-iw)/2:(oh-ih)/2,format=bgra"
        )).args(["-threads","1","-f","rawvideo"]);
    }
    let mut child = Decoder(
        cmd.arg("pipe:1")
            .stdin(Stdio::from(file))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("FFmpeg · {e}"))?,
    );
    let output = child.0.stdout.take().ok_or("Нет потока декодера")?;
    Ok((child, output))
}
fn audio(
    file: File,
    mime: &str,
    start: u64,
    end: Option<u64>,
    volume: Arc<AtomicU32>,
    speed: u32,
) -> vault::Result<(VideoSound, Decoder)> {
    let (sound, tx) = VideoSound::prepare(volume)?;
    let (child, mut input) = decoder(file, mime, start, end, Some(sound.rate()), speed)?;
    std::thread::Builder::new()
        .name("video-pcm".into())
        .spawn(move || {
            let mut bytes = [0u8; 4096];
            loop {
                let mut used = 0;
                while used < bytes.len() {
                    match input.read(&mut bytes[used..]) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => used += n,
                    }
                }
                if used < 4 {
                    break;
                }
                let samples = bytes[..used]
                    .chunks_exact(4)
                    .map(|p| {
                        let sample = |a, b| f32::from(i16::from_le_bytes([a, b])) / 32768.;
                        [sample(p[0], p[1]), sample(p[2], p[3])]
                    })
                    .collect();
                if tx.send(samples).is_err() || used < bytes.len() {
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok((sound, child))
}
struct Session {
    video: Decoder,
    sound: Option<(VideoSound, Decoder)>,
    frames: mpsc::Receiver<Vec<u8>>,
    first: u64,
    next: u64,
    elapsed: Duration,
    last: Instant,
    progress: Instant,
}
impl Session {
    fn start(req: &Request) -> vault::Result<Self> {
        let v = &req.vault;
        let path = &req.path;
        let first = req.start;
        let end = req.end;
        let (file, track, mime) = v.video_streams(path)?;
        if req.output.is_closed() {
            return Err("Отменено".into());
        }
        let (video, mut input) = decoder(file, mime, first, end, None, req.speed)?;
        let (tx, frames) = mpsc::sync_channel(2);
        std::thread::Builder::new()
            .name("video-bgra".into())
            .spawn(move || {
                loop {
                    let mut frame = vec![0; FRAME];
                    if input.read_exact(&mut frame).is_err() || tx.send(frame).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        if req.output.is_closed() {
            return Err("Отменено".into());
        }
        let sound = if req.preview {
            None
        } else {
            audio(track, mime, first, end, req.volume.clone(), req.speed).ok()
        };
        Ok(Self {
            video,
            sound,
            frames,
            first,
            next: 0,
            elapsed: Duration::ZERO,
            last: Instant::now(),
            progress: Instant::now(),
        })
    }
    fn tick(&mut self) -> vault::Result<Option<Vec<u8>>> {
        let now = Instant::now();
        if self.progress.elapsed() > Duration::from_secs(20) {
            return Err("Декодер не отвечает".into());
        }
        if self.next > 0 {
            if let Some((sound, _)) = &self.sound {
                sound.pause(false);
                self.elapsed = Duration::from_millis(sound.elapsed_ms());
                if sound.finished() {
                    self.sound = None
                }
            } else {
                self.elapsed += now.duration_since(self.last);
            }
        }
        self.last = now;
        let wanted = self.elapsed.as_millis() as u64 * FPS / 1000;
        let mut latest = None;
        while self.next <= wanted {
            match self.frames.try_recv() {
                Ok(bytes) => {
                    self.progress = now;
                    self.next += 1;
                    latest = Some(bytes);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) if latest.is_some() => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.next == 0
                        || self
                            .video
                            .0
                            .try_wait()
                            .ok()
                            .flatten()
                            .is_some_and(|s| !s.success())
                    {
                        return Err(
                            "Не удалось прочитать видео. Проверьте кодек и поддержку fd в FFmpeg"
                                .into(),
                        );
                    }
                    return Err("Воспроизведение завершено".into());
                }
            }
        }
        Ok(latest)
    }
}
// The stream and both decoders stay on one owner thread. Superseded seeks
// lose their receiver immediately, even during a blocking device open.
struct Request {
    speed: u32,
    preview: bool,
    vault: Arc<Vault>,
    path: String,
    start: u64,
    end: Option<u64>,
    volume: Arc<AtomicU32>,
    output: async_channel::Sender<vault::Result<Update>>,
}
struct Update {
    bytes: Vec<u8>,
    at: u64,
    audio: bool,
}
impl Request {
    fn play(&self) -> vault::Result<()> {
        if self.output.is_closed() {
            return Ok(());
        }
        let mut session = Session::start(self)?;
        while !self.output.is_closed() {
            if let Some(bytes) = session.tick()? {
                let offset = session
                    .next
                    .saturating_sub(1)
                    .saturating_mul(10 * u64::from(self.speed))
                    / FPS;
                let at = session
                    .first
                    .saturating_add(offset)
                    .min(self.end.unwrap_or(u64::MAX).saturating_sub(1));
                let update = Update {
                    bytes,
                    at,
                    audio: session.sound.is_some(),
                };
                if self.output.force_send(Ok(update)).is_err() || self.preview {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        Ok(())
    }
}
struct Feed {
    updates: async_channel::Receiver<vault::Result<Update>>,
    volume: Arc<AtomicU32>,
}
impl Feed {
    fn stop(&self) {
        self.volume.store(0, Ordering::Relaxed);
        self.updates.close();
    }
}
impl Drop for Feed {
    fn drop(&mut self) {
        self.stop()
    }
}
fn worker() -> vault::Result<async_channel::Sender<Request>> {
    let (tx, rx) = async_channel::bounded::<Request>(1);
    std::thread::Builder::new()
        .name("video-session".into())
        .spawn(move || {
            while let Ok(req) = rx.recv_blocking() {
                if let Err(e) = req.play() {
                    let _ = req.output.force_send(Err(e));
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(tx)
}
#[derive(Clone, Copy)]
enum Op {
    Speed,
    CopyTime,
    Louder,
    Quieter,
    Mute,
    Toggle,
    Restart,
    Forward,
    Back,
}
pub(super) struct Player {
    wake: async_channel::Sender<()>,
    worker: Option<async_channel::Sender<Request>>,
    session: Option<Feed>,
    volume: u32,
    speed: u32,
    muted: bool,
    has_audio: bool,
    obscured: Rc<Cell<bool>>,
    paused: Cell<bool>,
    action: Rc<Cell<Option<Op>>>,
    preview: bool,
    position: u64,
    image: Option<Arc<RenderImage>>,
    message: String,
}
impl Player {
    pub(super) fn new(wake: async_channel::Sender<()>, time: vault::MediaTime) -> Self {
        Self {
            wake,
            worker: None,
            session: None,
            volume: 100,
            speed: 100,
            muted: false,
            has_audio: true,
            obscured: Rc::default(),
            paused: Cell::new(false),
            action: Rc::default(),
            preview: false,
            position: time.milliseconds().0,
            image: None,
            message: String::new(),
        }
    }
    pub(super) fn running(&self) -> bool {
        self.session.is_some()
    }
    pub(super) fn pause_on_hide(&self) -> impl Fn() + use<> {
        let obscured = self.obscured.clone();
        let wake = self.wake.clone();
        let action = self.action.clone();
        let running = self.running();
        move || {
            // An idle worker sleeps until the next command. Don't leave a stale
            // pause pending for the user's next click after scrolling back.
            if running || action.take().is_some() {
                obscured.set(true);
                let _ = wake.try_send(());
            }
        }
    }
    pub(super) fn pause(&self) {
        self.action.take();
        if self.session.is_none() {
            return;
        }
        self.paused.set(true);
        if let Some(feed) = &self.session {
            feed.stop()
        }
    }
    fn gain(&self) -> u32 {
        if self.muted { 0 } else { self.volume }
    }
    fn start(
        &mut self,
        v: &Arc<Vault>,
        path: &str,
        start: u64,
        end: Option<u64>,
    ) -> vault::Result<()> {
        if self.worker.as_ref().is_none_or(|w| w.is_closed()) {
            self.worker = Some(worker()?);
        }
        let (output, updates) = async_channel::bounded(2);
        let volume = Arc::new(AtomicU32::new(self.gain()));
        let request = Request {
            speed: self.speed,
            preview: self.preview,
            vault: v.clone(),
            path: path.into(),
            start,
            end,
            volume: volume.clone(),
            output,
        };
        self.worker
            .as_ref()
            .unwrap()
            .force_send(request)
            .map_err(|_| "Поток проигрывателя завершён")?;
        self.session = Some(Feed { updates, volume });
        if !self.preview {
            self.has_audio = true;
        }
        Ok(())
    }
    fn set_speed(
        &mut self,
        speed: u32,
        v: &Arc<Vault>,
        path: &str,
        time: vault::MediaTime,
    ) -> vault::Result<()> {
        if self.speed == speed {
            return Ok(());
        }
        self.speed = speed;
        if self.running() && !self.paused.get() {
            self.session = None;
            let (start, end) = time.milliseconds();
            self.start(v, path, self.position.max(start), end)?;
            let _ = self.wake.try_send(());
        }
        Ok(())
    }
    pub(super) fn poll(
        &mut self,
        v: &Arc<Vault>,
        path: &str,
        time: vault::MediaTime,
        markdown: bool,
        cx: &mut Context<Desk>,
    ) -> bool {
        let (start, end) = time.milliseconds();
        let op = self.action.take();
        if self.obscured.replace(false) {
            self.pause();
            self.preview = false;
            self.session = None;
            return true;
        }
        if let Some(command) = op {
            if matches!(command, Op::Speed) {
                let speed = if self.speed >= 200 {
                    50
                } else {
                    self.speed + 25
                };
                if let Err(e) = self.set_speed(speed, v, path, time) {
                    self.message = e;
                }
                return true;
            }
            if matches!(command, Op::CopyTime) {
                self.message = match v.clipboard_video_time(path, self.position, markdown) {
                    Ok(link) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(link));
                        "Ссылка на текущий кадр скопирована".into()
                    }
                    Err(e) => e,
                };
                return true;
            }
            if matches!(command, Op::Louder | Op::Quieter | Op::Mute) {
                match command {
                    Op::Louder => {
                        self.volume = (self.volume + 10).min(100);
                        self.muted = false
                    }
                    Op::Quieter => {
                        self.volume = self.volume.saturating_sub(10);
                        self.muted = false
                    }
                    _ => {
                        self.muted = !self.muted;
                        if !self.muted && self.volume == 0 {
                            self.volume = 50
                        }
                    }
                }
                if let Some(feed) = &self.session
                    && !self.paused.get()
                {
                    feed.volume.store(self.gain(), Ordering::Relaxed)
                }
                return true;
            }
            if matches!(command, Op::Toggle) && self.session.is_some() && !self.paused.get() {
                self.pause();
                self.session = None;
                return true;
            } else {
                let at = match command {
                    Op::Toggle if self.paused.get() => self.position.max(start),
                    Op::Back => self.position.saturating_sub(10000).max(start),
                    Op::Forward => self
                        .position
                        .max(start)
                        .saturating_add(10000)
                        .min(end.unwrap_or(u64::MAX).saturating_sub(1)),
                    _ => start,
                };
                let preview = matches!(command, Op::Forward | Op::Back) && self.paused.get();
                self.session = None;
                self.position = at;
                self.preview = preview;
                self.paused.set(preview);
                self.message.clear();
                if let Err(e) = self.start(v, path, at, end) {
                    self.preview = false;
                    self.message = e
                }
                return true;
            }
        }
        if self.paused.get() && !self.preview {
            return self.session.take().is_some() || op.is_some();
        }
        let Some(s) = self.session.as_mut() else {
            return op.is_some();
        };
        match s.updates.try_recv() {
            Ok(Ok(Update { bytes, at, audio })) => {
                self.position = at;
                if self.preview {
                    self.session = None;
                    self.preview = false;
                } else {
                    self.has_audio = audio;
                }
                let buffer =
                    image::RgbaImage::from_raw(WIDTH, HEIGHT, bytes).expect("fixed BGRA frame");
                let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
                if let Some(old) = self.image.replace(image) {
                    cx.drop_image(old, None)
                }
                true
            }
            Err(async_channel::TryRecvError::Empty) => false,
            terminal => {
                self.preview = false;
                self.session = None;
                self.message = match terminal {
                    Ok(Err(e)) => e,
                    _ => "Декодер остановлен".into(),
                };
                true
            }
        }
    }
    pub(super) fn mcp(
        &mut self,
        action: super::mcp::Action,
        v: &Arc<Vault>,
        path: &str,
        time: vault::MediaTime,
    ) -> chekakobs_mcp::Reply {
        use super::mcp::Action;
        let playing = self.running() && !self.paused.get();
        if !matches!(action, Action::Inspect)
            && (self.obscured.get() || self.action.get().is_some())
        {
            return Err("Video controls busy. Refresh player state.");
        }
        let (start, end) = time.milliseconds();
        match action {
            Action::Inspect => {}
            Action::Pause => {
                self.pause();
                self.session = None;
                self.preview = false;
                self.paused.set(true);
            }
            Action::Play if playing => {}
            Action::Play | Action::Seek(_) | Action::Restart => {
                let at = match action {
                    Action::Seek(ms) => ms,
                    Action::Play if self.paused.get() => self.position.max(start),
                    _ => start,
                };
                self.session = None;
                self.preview = matches!(action, Action::Seek(_)) && !playing;
                self.paused.set(self.preview);
                self.position = at;
                self.message.clear();
                if let Err(e) = self.start(v, path, at, end) {
                    self.preview = false;
                    self.message = e;
                    return Err("Could not start video worker");
                }
                let _ = self.wake.try_send(());
            }
            Action::Speed(speed) => self
                .set_speed(speed, v, path, time)
                .map_err(|_| "Could not change speed")?,
            Action::Volume(percent) => self.volume = percent,
            Action::Mute(muted) => self.muted = muted,
        }
        if matches!(action, Action::Volume(_) | Action::Mute(_))
            && !self.paused.get()
            && let Some(feed) = &self.session
        {
            feed.volume.store(self.gain(), Ordering::Relaxed);
        }
        Ok(
            serde_json::json!({"playing":self.running() && !self.paused.get(),"positionMs":self.position,
            "speedPercent":self.speed,"volumePercent":self.volume,"muted":self.muted,"message":self.message,"previewPending":self.preview}),
        )
    }

    pub(super) fn view(&self) -> Div {
        let mut controls = div().flex().flex_wrap().gap_2().items_center().text_sm();
        let label = if self.paused.get() {
            "▶ Далее"
        } else if self.session.is_none() {
            "▶ Старт"
        } else {
            "Пауза"
        };
        let speed = match self.speed {
            50 => "0,5×",
            75 => "0,75×",
            125 => "1,25×",
            150 => "1,5×",
            175 => "1,75×",
            200 => "2×",
            _ => "1×",
        };
        for (id, text, command) in [
            ("toggle", label, Op::Toggle),
            ("back", "−10 с", Op::Back),
            ("forward", "+10 с", Op::Forward),
            ("restart", "С начала", Op::Restart),
            ("speed", speed, Op::Speed),
            ("quieter", "−", Op::Quieter),
            (
                "sound",
                if self.muted {
                    "Включить звук"
                } else {
                    "Звук"
                },
                Op::Mute,
            ),
            ("louder", "+", Op::Louder),
            ("copy-time", "Ссылка на время", Op::CopyTime),
        ] {
            let action = self.action.clone();
            let wake = self.wake.clone();
            controls = controls.child(
                div()
                    .id(id)
                    .cursor_pointer()
                    .rounded_md()
                    .px_2()
                    .py_1()
                    .bg(rgb(0x34343c))
                    .hover(|d| d.bg(rgb(0x56545f)))
                    .child(text)
                    .on_click(move |_, _, _| {
                        action.set(Some(command));
                        let _ = wake.try_send(());
                    }),
            );
        }
        let sec = self.position / 1000;
        controls = controls.child(format!("{}:{:02}", sec / 60, sec % 60));
        if self.session.is_some() && !self.has_audio {
            controls = controls.child("Без звука")
        } else {
            controls = controls.child(format!("{}%", self.gain()))
        }
        let mut screen = div()
            .min_h_0()
            .flex_1()
            .flex()
            .items_center()
            .justify_center();
        if let Some(frame) = &self.image {
            screen = screen.child(
                img(frame.clone())
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            )
        } else if self.session.is_some() {
            screen = screen.child("Открытие видео…")
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .bg(rgb(0x111111))
            .text_color(rgb(0xeeeeee))
            .child(screen)
            .when(!self.message.is_empty(), |d| d.child(self.message.clone()))
            .child(controls.p_2())
    }
}
