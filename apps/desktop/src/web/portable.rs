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

mod audio_status;
#[cfg(target_os = "macos")]
mod av;
#[cfg(windows)]
mod mf;
mod profile;
use audio_status::AudioStatus;
#[cfg(target_os = "macos")]
pub(crate) use av::av_reader;
#[cfg(windows)]
pub(crate) use mf::mf_thumbnail;
enum Stream {
    Audio(u32, bool),
    Video(profile::Output, bool),
}

mod error_text {
    pub(super) const CODEC: &str =
        "Не удалось прочитать видео. Проверьте кодек и поддержку fd в FFmpeg";
    pub(super) const AV_READ: &str = "AVFoundation не удалось прочитать видео. Для дополнительных кодеков можно установить FFmpeg";
    pub(super) const NO_FALLBACK: &str = "Нет резервного потока";
    pub(super) const THREAD_EXIT: &str = "Поток проигрывателя завершён";
    pub(super) const STOPPED: &str = "Декодер остановлен";
    pub(super) const TIMEOUT: &str = "Декодер не отвечает";
    pub(super) const CANCELLED: &str = "Отменено";
    pub(super) const NO_OUTPUT: &str = "Нет потока декодера";
    pub(super) const CONTAINER: &str = "Неподдерживаемый контейнер";
    pub(super) const INSTALL_FFMPEG: &str =
        "Для просмотра установите FFmpeg с поддержкой fd или задайте CK_FFMPEG";
    pub(super) const FFMPEG_PATH: &str =
        "CK_FFMPEG должен указывать на исполняемый файл по абсолютному пути";
}

#[cfg(windows)]
pub(super) fn system_tool(name: &str) -> Option<PathBuf> {
    use std::{
        os::windows::fs::MetadataExt,
        path::{Component, Prefix},
    };
    use windows::Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath},
    };
    // Never search the vault, working directory or PATH for an automatic fallback.
    // SAFETY: the shell returns a task-allocated, NUL-terminated known folder.
    let mut path = unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DONT_VERIFY, None).ok()?;
        let text = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        PathBuf::from(text.ok()?)
    };
    if !path.is_absolute()
        || !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
    {
        return None;
    }
    for part in ["FFmpeg", "bin", name] {
        path.push(part);
        let info = path.symlink_metadata().ok()?;
        if info.file_attributes() & 0x400 != 0
            || (if part == name {
                !info.is_file()
            } else {
                !info.is_dir()
            })
        {
            return None;
        }
    }
    Some(path)
}

fn executable() -> vault::Result<PathBuf> {
    if let Some(path) = std::env::var_os("CK_FFMPEG").map(PathBuf::from) {
        if path.is_absolute() && path.is_file() {
            return Ok(path);
        }
        return Err(error_text::FFMPEG_PATH.into());
    }
    #[cfg(windows)]
    let found = system_tool("ffmpeg.exe");
    #[cfg(not(windows))]
    let found = [
        "/usr/bin/ffmpeg",
        "/opt/homebrew/bin/ffmpeg",
        "/usr/local/bin/ffmpeg",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.is_absolute() && p.is_file());
    found.ok_or_else(|| error_text::INSTALL_FFMPEG.into())
}
fn decoder_process(tool: PathBuf) -> Command {
    let mut cmd = Command::new(&tool);
    // Keep the launch directory independent of the current vault or CLI cwd.
    if let Some(bin) = tool.parent() {
        cmd.current_dir(bin);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd
}

struct Decoder(Child);
impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn container(mime: &str) -> vault::Result<&'static str> {
    let container = match mime {
        "video/mp4" | "video/quicktime" | "video/3gpp" => "mov",
        "video/webm" | "video/x-matroska" => "matroska",
        "video/ogg" => "ogg",
        _ => return Err(error_text::CONTAINER.into()),
    };
    Ok(container)
}
fn decoder(
    file: File,
    mime: &str,
    at: u64,
    end: Option<u64>,
    stream: Stream,
    speed: u32,
) -> vault::Result<(Decoder, std::process::ChildStdout)> {
    #[cfg(target_os = "macos")]
    if let Some(mut cmd) = av::decoder_command(mime, at, end, &stream, speed)? {
        return pipe(&mut cmd, file, "AVFoundation");
    }
    let container = container(mime)?;
    let mut cmd = decoder_process(executable()?);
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
    match stream {
        Stream::Audio(rate, native) => {
            debug_assert!(!native);
            let mut filter = "aresample=async=1:first_pts=0".to_owned();
            if speed != 100 {
                filter.push_str(&format!(",atempo={:.2}", speed as f64 / 100.));
            }
            cmd.args(["-map", "0:a:0", "-vn", "-ac", "2", "-ar"])
                .arg(rate.to_string())
                .args(["-af", &filter, "-f", "s16le"]);
        }
        Stream::Video(format, single) => {
            if single {
                cmd.args(["-frames:v", "1"]);
            }
            cmd.args(["-map", "0:V:0", "-an", "-vf"])
                .arg(format.filter(speed))
                .args(["-threads", "1", "-f", "rawvideo"]);
        }
    }
    pipe(cmd.arg("pipe:1"), file, "FFmpeg")
}

fn pipe(
    cmd: &mut Command,
    file: File,
    label: &str,
) -> vault::Result<(Decoder, std::process::ChildStdout)> {
    let mut child = Decoder(
        cmd.stdin(Stdio::from(file))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{label} · {e}"))?,
    );
    let output = child.0.stdout.take().ok_or(error_text::NO_OUTPUT)?;
    Ok((child, output))
}
fn audio(
    file: File,
    mime: &str,
    start: u64,
    end: Option<u64>,
    volume: Arc<AtomicU32>,
    speed: u32,
    native: bool,
) -> std::result::Result<(VideoSound, Decoder), AudioStatus> {
    let (sound, tx) = VideoSound::prepare(volume).map_err(|_| AudioStatus::DeviceError)?;
    let (child, mut input) = decoder(
        file,
        mime,
        start,
        end,
        Stream::Audio(sound.rate(), native),
        speed,
    )
    .map_err(|_| AudioStatus::DecoderError)?;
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
                    .as_chunks::<4>()
                    .0
                    .iter()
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
        .map_err(|_| AudioStatus::Unavailable)?;
    Ok((sound, child))
}
enum Tick {
    Pending,
    Frame(Vec<u8>),
    End,
}

// Do not let a silent decoder or a disconnected audio device freeze video.
// Only retry before the first sample, so an audible prefix is never replayed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AudioStep {
    Wait,
    Retry,
    Release,
}
fn audio_step(played: bool, finished: bool, stalled: Duration, can_retry: bool) -> AudioStep {
    if !finished && stalled < Duration::from_secs(3) {
        AudioStep::Wait
    } else if !played && can_retry {
        AudioStep::Retry
    } else {
        AudioStep::Release
    }
}

struct Session {
    audio_progress: Option<Instant>,
    audio_backup: Option<(File, &'static str)>,
    #[cfg(target_os = "macos")]
    fallback: Option<(File, &'static str)>,
    format: profile::Output,
    video: Decoder,
    sound: Option<(VideoSound, Decoder)>,
    audio_status: AudioStatus,
    frames: mpsc::Receiver<Vec<u8>>,
    first: u64,
    next: u64,
    elapsed: Duration,
    last: Instant,
    progress: Instant,
}
impl Session {
    fn start(req: &Request, cache: &mut profile::Cache) -> vault::Result<Self> {
        let v = &req.vault;
        let path = &req.path;
        let (mut file, track, mime) = v.video_streams(path)?;
        if let Some((_, expected)) = &req.thumbnail
            && profile::stamp(&file) != Some(*expected)
        {
            return Err(error_text::CANCELLED.into());
        }
        if req.output.is_closed() {
            return Err(error_text::CANCELLED.into());
        }
        let format = cache.output(&mut file, mime, req)?;
        Self::decode(req, file, track, mime, format)
    }

    fn decode(
        req: &Request,
        file: File,
        track: File,
        mime: &'static str,
        format: profile::Output,
    ) -> vault::Result<Self> {
        let first = req.start;
        let end = req.end;
        // Native video uses pread. Its fallback keeps a handle to the same
        // file without duplicating or disturbing the separate audio stream.
        #[cfg(target_os = "macos")]
        let mut fallback = if format.native && executable().is_ok() {
            file.try_clone().ok().map(|video| (video, mime))
        } else {
            None
        };
        let started = Self::video_stream(req, file, mime, format);
        #[cfg(target_os = "macos")]
        let (format, started) = match started {
            Err(_) if fallback.is_some() && !req.output.is_closed() => {
                let (video, mime) = fallback.take().ok_or(error_text::NO_FALLBACK)?;
                let external = profile::Output {
                    native: false,
                    ..format
                };
                (external, Self::video_stream(req, video, mime, external))
            }
            result => (format, result),
        };
        let (video, frames) = started?;
        if req.output.is_closed() {
            return Err(error_text::CANCELLED.into());
        }
        let audio_backup = if !req.preview && format.audio.native() && executable().is_ok() {
            track.try_clone().ok().map(|file| (file, mime))
        } else {
            None
        };
        let (sound, audio_status) = if req.preview || matches!(format.audio, profile::Audio::None) {
            (
                None,
                if format.has_audio_track == Some(false) {
                    AudioStatus::NoTrack
                } else {
                    AudioStatus::Unavailable
                },
            )
        } else {
            AudioStatus::started(audio(
                track,
                mime,
                first,
                end,
                req.volume.clone(),
                req.speed,
                format.audio.native(),
            ))
        };
        Ok(Self {
            audio_status,
            audio_progress: None,
            audio_backup: audio_backup.filter(|_| audio_status != AudioStatus::DeviceError),
            #[cfg(target_os = "macos")]
            fallback,
            format,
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
    fn video_stream(
        req: &Request,
        file: File,
        mime: &'static str,
        format: profile::Output,
    ) -> vault::Result<(Decoder, mpsc::Receiver<Vec<u8>>)> {
        let (video, mut input) = decoder(
            file,
            mime,
            req.start,
            req.end,
            Stream::Video(format, req.preview),
            req.speed,
        )?;
        let single = req.preview;
        let (tx, frames) = mpsc::sync_channel(2);
        std::thread::Builder::new()
            .name("video-bgra".into())
            .spawn(move || {
                loop {
                    let mut frame = vec![0; format.frame_bytes()];
                    if input.read_exact(&mut frame).is_err() || tx.send(frame).is_err() || single {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok((video, frames))
    }

    fn update_clock(&mut self, req: &Request, now: Instant) {
        let mut completion = None;
        let step = if let Some((sound, _)) = &self.sound {
            sound.pause(false);
            let elapsed = Duration::from_millis(sound.elapsed_ms());
            let progress = self.audio_progress.get_or_insert(now);
            if elapsed > self.elapsed {
                *progress = now;
                self.elapsed = elapsed;
            }
            let played = sound.has_played();
            completion = sound.completion().map(|result| result.is_ok());
            if played {
                self.audio_status = AudioStatus::Active;
                self.format.has_audio_track = Some(true);
            }
            if played || completion == Some(false) {
                self.audio_backup = None;
            }
            audio_step(
                played,
                completion.is_some(),
                now.duration_since(*progress),
                self.audio_backup.is_some(),
            )
        } else if self.audio_backup.is_some() {
            // The native helper failed before its output stream was ready.
            AudioStep::Retry
        } else {
            self.elapsed += now.duration_since(self.last);
            return;
        };
        if step == AudioStep::Wait {
            return;
        }
        self.audio_progress = None;
        if let Some((sound, mut decoder)) = self.sound.take() {
            let (played, ms) = sound.stop_and_position();
            let failed = decoder
                .0
                .try_wait()
                .ok()
                .flatten()
                .is_some_and(|s| !s.success());
            self.audio_status =
                AudioStatus::released(played, completion, failed, self.format.has_audio_track);
            drop(decoder);
            self.elapsed = Duration::from_millis(ms);
            if played {
                self.audio_backup = None;
                return;
            }
        }
        if step == AudioStep::Retry
            && let Some((mut file, mime)) = self.audio_backup.take()
            && !req.output.is_closed()
            && std::io::Seek::rewind(&mut file).is_ok()
        {
            self.format.audio = profile::Audio::External;
            (self.sound, self.audio_status) = AudioStatus::started(audio(
                file,
                mime,
                self.first,
                req.end,
                req.volume.clone(),
                req.speed,
                false,
            ));
        }
    }

    fn tick(&mut self, req: &Request) -> vault::Result<Tick> {
        let now = Instant::now();
        if self.progress.elapsed() > Duration::from_secs(20) {
            return Err(error_text::TIMEOUT.into());
        }
        if self.next > 0 {
            self.update_clock(req, now);
        }
        self.last = now;
        let wanted =
            (self.elapsed.as_micros() * u128::from(self.format.milli_fps) / 1_000_000_000) as u64;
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
                        if self.format.native {
                            return Err(error_text::AV_READ.into());
                        }
                        return Err(error_text::CODEC.into());
                    }
                    return Ok(Tick::End);
                }
            }
        }
        Ok(latest.map_or(Tick::Pending, Tick::Frame))
    }
}
// The stream and both decoders stay on one owner thread. Superseded seeks
// lose their receiver immediately, even during a blocking device open.
struct Request {
    // Set only for a hover. Reject a replacement between reading the
    // duration, opening the decoder and handing back its first frame.
    thumbnail: Option<(File, profile::Stamp)>,
    wake: async_channel::Sender<()>,
    viewport: Option<(u32, u32)>,
    speed: u32,
    preview: bool,
    vault: Arc<Vault>,
    path: String,
    start: u64,
    end: Option<u64>,
    volume: Arc<AtomicU32>,
    output: async_channel::Sender<vault::Result<Update>>,
}
impl Drop for Request {
    fn drop(&mut self) {
        self.output.close();
        let _ = self.wake.try_send(());
    }
}

struct Update {
    format: profile::Output,
    bytes: Vec<u8>,
    at: u64,
    audio: AudioStatus,
}
impl Request {
    fn verify_thumbnail(&self) -> vault::Result<()> {
        if let Some((source, expected)) = &self.thumbnail {
            if profile::stamp(source) != Some(*expected) || self.output.is_closed() {
                return Err(error_text::CANCELLED.into());
            }
            let (current, _) = self.vault.video_source(&self.path)?;
            if profile::stamp(&current) != Some(*expected) {
                return Err(error_text::CANCELLED.into());
            }
        }
        Ok(())
    }

    fn play(&self, cache: &mut profile::Cache) -> vault::Result<()> {
        if self.output.is_closed() {
            return Ok(());
        }
        #[cfg(windows)]
        if self.thumbnail.is_some() && std::env::var_os("CK_FFMPEG").is_none() {
            if let Some(frame) = mf::read(self) {
                self.verify_thumbnail()?;
                let _ = self.output.try_send(Ok(frame));
                return Ok(());
            }
            self.verify_thumbnail()?;
        }
        let mut session = Session::start(self, cache)?;
        while !self.output.is_closed() {
            let tick = match session.tick(self) {
                #[cfg(target_os = "macos")]
                Err(_)
                    if session.next == 0
                        && session.fallback.is_some()
                        && !self.output.is_closed() =>
                {
                    // Audio is paused until the first frame. Preserve its decoder,
                    // buffered samples and device while switching only the picture.
                    let (video, mime) = session.fallback.take().ok_or(error_text::NO_FALLBACK)?;
                    session.format.native = false;
                    (session.video, session.frames) =
                        Session::video_stream(self, video, mime, session.format)?;
                    session.progress = Instant::now();
                    continue;
                }
                result => result?,
            };
            if matches!(tick, Tick::End) {
                // Dropping the sender lets the UI drain the last queued frames.
                break;
            }
            if let Tick::Frame(bytes) = tick {
                #[cfg(target_os = "macos")]
                {
                    session.fallback = None;
                    if session.next == 1 && !session.format.native {
                        cache.use_external_video();
                    }
                    // Reuse a working audio fallback for seeks on the same file.
                    // A missing device or an empty segment must not poison the cache.
                    if matches!(session.format.audio, profile::Audio::External)
                        && session
                            .sound
                            .as_ref()
                            .is_some_and(|(sound, _)| sound.has_played())
                    {
                        cache.use_external_audio();
                    }
                }
                let offset = session
                    .next
                    .saturating_sub(1)
                    .saturating_mul(10_000 * u64::from(self.speed))
                    / session.format.milli_fps;
                let at = session
                    .first
                    .saturating_add(offset)
                    .min(self.end.unwrap_or(u64::MAX).saturating_sub(1));
                self.verify_thumbnail()?;
                let update = Update {
                    format: session.format,
                    bytes,
                    at,
                    audio: session.audio_status,
                };
                if self.output.force_send(Ok(update)).is_err() {
                    break;
                }
                let _ = self.wake.try_send(());
                if self.preview {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        Ok(())
    }
}
/// A dedicated one-frame request shares the player codec selection, never
/// its session, position or audio device. Dropping the hover task drops the
/// only receiver, which cancels both metadata probing and frame decoding.
pub(crate) async fn thumbnail(
    vault: Arc<Vault>,
    path: String,
    time: vault::MediaTime,
    source: File,
    timeout: impl std::future::Future,
) -> Option<(Arc<RenderImage>, [u32; 2], Option<u64>)> {
    use std::task::Poll;
    let (start, end) = time.milliseconds();
    let (output, updates) = async_channel::bounded(1);
    let stamp = profile::stamp(&source)?;
    let request = Request {
        thumbnail: Some((source, stamp)),
        wake: async_channel::bounded(1).0,
        viewport: Some((640, 360)),
        speed: 100,
        preview: true,
        vault,
        path,
        start,
        end,
        volume: Arc::new(AtomicU32::new(0)),
        output,
    };
    worker().ok()?.try_send(request).ok()?;
    let mut receive = std::pin::pin!(updates.recv());
    let mut timer = std::pin::pin!(timeout);
    let update = std::future::poll_fn(|cx| {
        if let Poll::Ready(value) = receive.as_mut().poll(cx) {
            return Poll::Ready(value.ok().and_then(|r| r.ok()));
        }
        timer.as_mut().poll(cx).map(|_| None)
    })
    .await?;
    let format = update.format;
    let buffer = image::RgbaImage::from_raw(format.width, format.height, update.bytes)?;
    let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
    Some((image, [format.width, format.height], format.duration))
}

struct Feed {
    waiting: bool,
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
            let mut cache = profile::Cache::default();
            while let Ok(req) = rx.recv_blocking() {
                if let Err(e) = req.play(&mut cache) {
                    let _ = req.output.force_send(Err(e));
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(tx)
}
use super::controls::{Controls, Op};
// UI events may arrive faster than the worker wake-up channel drains.
// Only adjacent absolute seeks supersede each other. Relative steps, mute,
// speed and play/pause must retain their order.
#[derive(Default)]
struct Commands(
    std::cell::RefCell<std::collections::VecDeque<Op>>,
    std::cell::Cell<u64>,
);
impl Commands {
    fn changed(&self) {
        self.1.set(self.1.get().wrapping_add(1));
    }
    fn push(&self, op: Op) {
        self.changed();
        let mut q = self.0.borrow_mut();
        if matches!(op, Op::Seek(_) | Op::Percent(_))
            && matches!(q.back(), Some(Op::Seek(_) | Op::Percent(_)))
        {
            q.pop_back();
        }
        if q.len() >= 64 {
            let at = q
                .iter()
                .position(|op| matches!(op, Op::Forward | Op::Back | Op::Louder | Op::Quieter))
                .unwrap_or(0);
            q.remove(at);
        }
        q.push_back(op);
    }
    fn pop(&self) -> Option<Op> {
        self.0.borrow_mut().pop_front()
    }
    fn pending(&self) -> bool {
        !self.0.borrow().is_empty()
    }
    fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

pub(super) struct Player {
    viewport: Rc<Cell<Option<(u32, u32)>>>,
    format: profile::Output,
    wake: async_channel::Sender<()>,
    worker: Option<async_channel::Sender<Request>>,
    session: Option<Feed>,
    volume: u32,
    speed: u32,
    muted: bool,
    audio_status: AudioStatus,
    webview_error: Option<u64>,
    obscured: Rc<Cell<bool>>,
    paused: Cell<bool>,
    ended: bool,
    action: Rc<Commands>,
    preview: bool,
    position: u64,
    displayed_at: Option<u64>,
    restoring: bool,
    segment: (u64, Option<u64>),
    duration: Option<u64>,
    metadata: Option<mpsc::Receiver<Option<u64>>>,
    image: Option<Arc<RenderImage>>,
    message: String,
}
impl Player {
    pub(super) fn new(wake: async_channel::Sender<()>, time: vault::MediaTime) -> Self {
        Self {
            viewport: Rc::default(),
            format: profile::Output::fallback(),
            wake,
            worker: None,
            session: None,
            volume: 100,
            speed: 100,
            muted: false,
            audio_status: AudioStatus::Starting,
            webview_error: None,
            obscured: Rc::default(),
            paused: Cell::new(false),
            ended: false,
            action: Rc::default(),
            preview: false,
            position: time.milliseconds().0,
            displayed_at: None,
            restoring: false,
            segment: time.milliseconds(),
            duration: None,
            metadata: None,
            image: None,
            message: String::new(),
        }
    }
    #[cfg(windows)]
    pub(super) fn from_webview(
        wake: async_channel::Sender<()>,
        time: vault::MediaTime,
        state: &serde_json::Value,
    ) -> Self {
        let mut player = Self::new(wake, time);
        player.webview_error = state["error"].as_u64();
        if let Some(ms) = state["positionMs"]
            .as_u64()
            .filter(|ms| *ms >= player.segment.0 && player.segment.1.is_none_or(|end| *ms < end))
        {
            player.position = ms;
        }
        player.volume = state["volumePercent"].as_u64().unwrap_or(100).min(100) as u32;
        player.muted = state["muted"].as_bool().unwrap_or(false);
        player.speed = state["speedPercent"]
            .as_u64()
            .filter(|n| matches!(n, 50 | 75 | 100 | 125 | 150 | 175 | 200))
            .unwrap_or(100) as u32;
        player
    }

    pub(super) fn backend(&self) -> &'static str {
        if self.format.native {
            "avfoundation"
        } else if cfg!(target_os = "macos") && self.image.is_none() && self.session.is_some() {
            "detecting"
        } else {
            "ffmpeg"
        }
    }
    pub(super) fn playback(&self) -> vault::VideoPlayback {
        vault::VideoPlayback {
            position_ms: if self.ended || !self.accepts_position(self.position) {
                self.segment.0
            } else {
                self.position
            },
            speed_percent: self.speed,
            volume_percent: self.volume,
            muted: self.muted,
        }
    }

    pub(super) fn restore(&mut self, state: vault::VideoPlayback) {
        self.speed = state.speed_percent;
        self.volume = state.volume_percent;
        self.muted = state.muted;
        self.position = state.position_ms;
    }

    pub(super) fn prepare(&mut self, v: Arc<Vault>, path: String, cx: &App) {
        // Fetch only the first video frame. Never open the audio device until Play.
        self.paused.set(true);
        self.preview = true;
        if let Err(message) = self.start(&v, &path, self.position, self.segment.1) {
            self.preview = false;
            self.message = message;
        } else {
            self.restoring = self.position > self.segment.0;
        }
        let _ = self.wake.try_send(());
        let (tx, rx) = mpsc::channel();
        self.metadata = Some(rx);
        let wake = self.wake.clone();
        cx.background_executor()
            .spawn(async move {
                let duration = v.video_duration_ms(&path);
                if tx.send(duration).is_ok() {
                    let _ = wake.try_send(());
                }
            })
            .detach();
    }

    fn jump_position(&self, forward: bool) -> u64 {
        let start = self.segment.0;
        if !forward {
            return self.position.saturating_sub(10_000).max(start);
        }
        let target = self.position.max(start).saturating_add(10_000);
        self.timeline_end().map_or(target, |end| {
            target.min(self.last_seek_position(end).max(self.position.min(end - 1)))
        })
    }

    fn percent_position(&self, percent: u8) -> Option<u64> {
        let end = self.timeline_end()?;
        super::controls::percent_position(
            self.segment.0,
            end,
            self.last_seek_position(end),
            percent,
        )
    }
    fn timeline_end(&self) -> Option<u64> {
        super::controls::timeline_end(self.segment, self.duration)
    }

    pub(super) fn duration(&self) -> Option<u64> {
        self.duration
    }

    fn accepts_position(&self, ms: u64) -> bool {
        super::controls::contains_position(self.segment, self.duration, ms)
    }

    fn last_seek_position(&self, end: u64) -> u64 {
        super::controls::last_seek_position(self.segment.0, end, self.format.source_fps, self.speed)
    }

    pub(super) fn timestamp(&self) -> Option<u64> {
        self.displayed_at.filter(|&at| {
            at == self.position
                && self.accepts_position(at)
                && !self.action.pending()
                && !self.obscured.get()
                && !self.session.as_ref().is_some_and(|s| s.waiting)
        })
    }

    pub(super) fn wake_if_pending(&self) {
        // Commands, end-of-stream and frame events may coalesce into one
        // wake-up. A command can finish before consuming the last frame.
        if self.action.pending()
            || self
                .session
                .as_ref()
                .is_some_and(|feed| !feed.updates.is_empty() || feed.updates.is_closed())
        {
            let _ = self.wake.try_send(());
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
            if running || action.pending() {
                action.clear();
                obscured.set(true);
                let _ = wake.try_send(());
            }
        }
    }
    pub(super) fn pause(&self) {
        self.action.clear();
        self.stop_feed();
    }
    fn stop_feed(&self) {
        // An in-flight still has no audio and ends after one frame. Closing
        // its receiver here would be indistinguishable from decoder failure.
        if self.session.is_none() || self.preview {
            return;
        }
        self.paused.set(true);
        if let Some(feed) = &self.session {
            feed.stop();
            let _ = self.wake.try_send(());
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
        self.restoring = false;
        if self.worker.as_ref().is_none_or(|w| w.is_closed()) {
            self.worker = Some(worker()?);
        }
        // An occluded or slow window needs only the most recent decoded frame.
        let (output, updates) = async_channel::bounded(1);
        let volume = Arc::new(AtomicU32::new(self.gain()));
        let request = Request {
            thumbnail: None,
            wake: self.wake.clone(),
            viewport: self.viewport.get(),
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
            .map_err(|_| error_text::THREAD_EXIT)?;
        self.ended = false;
        self.session = Some(Feed {
            waiting: true,
            updates,
            volume,
        });
        if !self.preview {
            self.audio_status = AudioStatus::Starting;
        }
        Ok(())
    }
    fn pause_at_frame(&mut self, v: &Arc<Vault>, path: &str) -> vault::Result<()> {
        // A paused seek is already silent. Let it deliver the requested frame.
        if self.preview {
            return Ok(());
        }
        let pending = self.session.as_ref().is_some_and(|s| s.waiting);
        self.stop_feed();
        self.session = None;
        self.paused.set(true);
        if pending && self.accepts_position(self.position) {
            self.preview = true;
            if let Err(e) = self.start(v, path, self.position, self.segment.1) {
                self.preview = false;
                self.message = e.clone();
                return Err(e);
            }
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
        cx: &mut Context<Desk>,
    ) -> bool {
        let (start, end) = time.milliseconds();
        let mut metadata_changed = false;
        if let Some(rx) = &self.metadata {
            match rx.try_recv() {
                Ok(duration) => {
                    self.duration = self.format.duration.or(duration);
                    self.metadata = None;
                    metadata_changed = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.metadata = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let op = self.action.pop();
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
                let _ = self.pause_at_frame(v, path);
                return true;
            } else {
                let at = match command {
                    Op::Toggle if self.paused.get() && !self.ended => self.position.max(start),
                    Op::Seek(ms) => ms,
                    Op::Percent(percent) => match self.percent_position(percent) {
                        Some(at) => at,
                        None => return metadata_changed,
                    },
                    Op::Back => self.jump_position(false),
                    Op::Forward => self.jump_position(true),
                    _ => start,
                };
                // Metadata may have shortened the interval since the bar was drawn.
                if !self.accepts_position(at) {
                    return metadata_changed;
                }
                let preview = matches!(
                    command,
                    Op::Forward | Op::Back | Op::Seek(_) | Op::Percent(_)
                ) && (self.paused.get() || !self.running());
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
            return self.session.take().is_some() || op.is_some() || metadata_changed;
        }
        let Some(s) = self.session.as_mut() else {
            return op.is_some() || metadata_changed;
        };
        match s.updates.try_recv() {
            Ok(Ok(Update {
                format,
                bytes,
                at,
                audio,
            })) => {
                self.restoring = false;
                self.format = format;
                // Prefer the active decoder's metadata over the early demuxer hint.
                self.duration = format.duration.or(self.duration);
                s.waiting = false;
                self.displayed_at = Some(at);
                self.position = at;
                if self.preview {
                    self.session = None;
                    self.preview = false;
                } else {
                    self.audio_status = audio;
                }
                let buffer = image::RgbaImage::from_raw(format.width, format.height, bytes)
                    .expect("fixed BGRA frame");
                let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
                if let Some(old) = self.image.replace(image) {
                    cx.drop_image(old, None)
                }
                true
            }
            Err(async_channel::TryRecvError::Empty) => metadata_changed,
            terminal => {
                // A saved file may have been shortened since the layout was captured.
                // Retry a still at the original start, never autoplay or extend its range.
                if self.restoring && self.preview && s.waiting {
                    self.session = None;
                    self.position = start;
                    if let Err(message) = self.start(v, path, start, end) {
                        self.preview = false;
                        self.message = message;
                    }
                    return true;
                }
                let received_frame = !s.waiting;
                self.preview = false;
                self.session = None;
                self.ended =
                    matches!(terminal, Err(async_channel::TryRecvError::Closed)) && received_frame;
                self.message = match terminal {
                    Ok(Err(e)) => e,
                    _ if self.ended => String::new(),
                    _ => error_text::STOPPED.into(),
                };
                true
            }
        }
    }
    pub(super) fn review_epoch(&self) -> Option<u64> {
        (!self.action.pending()).then(|| self.action.1.get())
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
        if !matches!(action, Action::Inspect) && (self.obscured.get() || self.action.pending()) {
            return Err("Video controls busy. Refresh player state.");
        }
        if !matches!(action, Action::Inspect | Action::CopyTime) {
            self.action.changed();
        }
        let (start, end) = time.milliseconds();
        match action {
            Action::Inspect => {}
            #[cfg(windows)]
            Action::Control(_) => return Err("Native control on portable player"),
            Action::CopyTime => return Err("Use the video timestamp handler"),
            Action::Pause => self
                .pause_at_frame(v, path)
                .map_err(|_| "Could not load paused frame")?,
            Action::Play if playing => {}
            Action::Play
            | Action::Seek(_)
            | Action::Percent(_)
            | Action::Jump { .. }
            | Action::Restart => {
                let at = match action {
                    Action::Seek(ms) => ms,
                    Action::Percent(percent) => self
                        .percent_position(percent)
                        .ok_or("Video duration or segment end unavailable")?,
                    Action::Jump { forward } => self.jump_position(forward),
                    Action::Play if self.paused.get() && !self.ended => self.position.max(start),
                    _ => start,
                };
                if !self.accepts_position(at) {
                    return Err("Position outside video duration or segment");
                }
                self.session = None;
                self.preview = matches!(
                    action,
                    Action::Seek(_) | Action::Percent(_) | Action::Jump { .. }
                ) && !playing;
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
        Ok(self.snapshot())
    }

    fn current_audio(&self) -> Option<AudioStatus> {
        if self.preview || self.paused.get() || self.session.as_ref()?.waiting {
            return None;
        }
        Some(self.audio_status)
    }

    pub(super) fn snapshot(&self) -> serde_json::Value {
        serde_json::json!({"backend":self.backend(),"playing":self.running() && !self.paused.get(),"positionMs":self.position,
            "webViewError":self.webview_error,
            "hasAudioTrack":self.image.as_ref().and_then(|_|self.format.has_audio_track),
            "audioBackend":self.image.as_ref().and_then(|_|self.format.audio.backend()),
            "audioOutputActive":self.current_audio().map(AudioStatus::output_open),
            "audioStatus":self.current_audio(),
            "outputFrame":self.image.as_ref().map(|_|serde_json::json!({"width":self.format.width,"height":self.format.height,"fps":self.format.milli_fps as f64/1000.,"adaptive":self.format.measured,"headerHint":self.format.header_hint})),
            "durationMs":self.duration,"durationPending":self.duration.is_none() && self.metadata.is_some(),
            "sourceFps":self.format.source_fps,
            "lastSeekMs":self.timeline_end().map(|end| self.last_seek_position(end)),
            "timelineEndMs":self.timeline_end(),"seeking":self.session.as_ref().is_some_and(|s| s.waiting),
            "ended":self.ended,"timestampMs":self.timestamp(),
            "readyState":if self.timestamp().is_some(){2}else if self.duration.is_some(){1}else{0},
            "error":if self.session.is_none() && !self.ended && !self.message.is_empty(){Some(3)}else{None},
            "speedPercent":self.speed,"volumePercent":self.volume,"muted":self.muted,"message":self.message,"previewPending":self.preview})
    }

    pub(super) fn dispatch(&self, op: Op) {
        self.action.push(op);
        let _ = self.wake.try_send(());
    }

    fn playback_message(&self, lang: vault::UiLanguage) -> String {
        if self.message.is_empty()
            && let Some(audio) = self.current_audio()
        {
            return audio.notice(lang).to_owned();
        }
        if self.message.is_empty() || lang == vault::UiLanguage::Ru {
            return self.message.clone();
        }
        let message = self.message.as_str();
        match message {
            error_text::FFMPEG_PATH => {
                "Set CK_FFMPEG to the absolute path of the FFmpeg executable."
            }
            error_text::INSTALL_FFMPEG => "Install FFmpeg with fd support or set CK_FFMPEG.",
            error_text::CONTAINER => "Unsupported video container",
            error_text::NO_OUTPUT => "Decoder output unavailable",
            error_text::CANCELLED => "Cancelled",
            error_text::TIMEOUT => "Video decoder timed out",
            error_text::STOPPED | error_text::THREAD_EXIT => "Video decoder stopped",
            error_text::NO_FALLBACK => "Fallback stream unavailable",
            error_text::AV_READ => {
                "AVFoundation could not read this video. Install FFmpeg for additional codecs."
            }
            error_text::CODEC => "Could not read the video. Check codec and fd support in FFmpeg.",
            other => other,
        }
        .to_owned()
    }

    pub(super) fn controls(&self, lang: vault::UiLanguage) -> Controls {
        let action = self.action.clone();
        let wake = self.wake.clone();
        let end = self.timeline_end();
        Controls {
            start: self.segment.0,
            end,
            last: end.map(|limit| self.last_seek_position(limit)),
            position: self.position,
            speed: self.speed,
            volume: self.gain(),
            muted: self.muted,
            playing: self.running() && !self.paused.get(),
            ended: self.ended,
            silent: self.format.has_audio_track == Some(false)
                || self
                    .current_audio()
                    .is_some_and(|audio| !audio.output_open()),
            message: self.playback_message(lang),
            dispatch: Rc::new(move |op| {
                action.push(op);
                let _ = wake.try_send(());
            }),
        }
    }

    pub(super) fn view(&self, lang: vault::UiLanguage) -> Div {
        // Use the physical viewport on the next play or seek. Dragging a
        // splitter must never restart the decoder or interrupt sound.
        let viewport = self.viewport.clone();
        let measure = gpui::canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                let pixels = |n: gpui::Pixels| (f32::from(n) * w.scale_factor()).ceil() as u32;
                let size = (pixels(bounds.size.width), pixels(bounds.size.height));
                if size.0 > 0 && size.1 > 0 {
                    viewport.set(Some(size));
                }
            },
        )
        .absolute()
        .size_full();
        let mut screen = div()
            .relative()
            .child(measure)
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
            screen = screen.child(lang.text("Открытие видео…", "Opening video…"))
        }
        let dispatch = self.controls(lang).dispatch;
        div()
            .size_full()
            .bg(rgb(0x111111))
            .text_color(rgb(0xeeeeee))
            .child(
                screen
                    .size_full()
                    .id("play-video")
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        dispatch(Op::Toggle);
                    }),
            )
    }
}

#[cfg(test)]
mod audio_tests {
    use super::{AudioStep, Duration, audio_step};

    #[test]
    fn audio_stall_retries_only_before_the_first_sample() {
        let short = Duration::from_millis(2999);
        let stalled = Duration::from_secs(3);
        assert_eq!(audio_step(false, false, short, true), AudioStep::Wait);
        assert_eq!(audio_step(false, false, stalled, true), AudioStep::Retry);
        assert_eq!(audio_step(false, true, short, true), AudioStep::Retry);
        assert_eq!(audio_step(false, false, stalled, false), AudioStep::Release);
        assert_eq!(audio_step(true, true, short, true), AudioStep::Release);
        assert_eq!(audio_step(true, false, stalled, true), AudioStep::Release);
        assert_eq!(audio_step(true, false, short, false), AudioStep::Wait);
    }
}

#[cfg(test)]
mod command_tests {
    use super::{Commands, Op};

    #[test]
    fn rapid_video_commands_preserve_relative_steps_and_transport_order() {
        let q = Commands::default();
        for op in [
            Op::Forward,
            Op::Forward,
            Op::Seek(200),
            Op::Percent(50),
            Op::Mute,
            Op::Toggle,
            Op::Seek(400),
        ] {
            q.push(op);
        }
        assert!(matches!(q.pop(), Some(Op::Forward)));
        assert!(matches!(q.pop(), Some(Op::Forward)));
        assert!(matches!(q.pop(), Some(Op::Percent(50))));
        assert!(matches!(q.pop(), Some(Op::Mute)));
        assert!(matches!(q.pop(), Some(Op::Toggle)));
        assert!(matches!(q.pop(), Some(Op::Seek(400))));
        assert!(!q.pending());
        q.push(Op::Toggle);
        for _ in 0..80 {
            q.push(Op::Back);
        }
        assert!(matches!(q.pop(), Some(Op::Toggle)));
        q.clear();
        assert!(!q.pending());
    }
}
