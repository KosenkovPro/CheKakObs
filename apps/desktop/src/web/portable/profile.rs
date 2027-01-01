//! Probe the already selected stream on the decoder thread. No path, URL,
//! attached picture, or unbounded metadata is passed through to the UI.
use super::{Command, Decoder, Duration, File, Instant, Read, Request, Stdio};
use std::io::Seek;

#[derive(Clone, Copy)]
struct Source {
    header_hint: bool,
    width: f64,
    height: f64,
    fps: Option<f64>,
    duration: Option<u64>,
    audio: Audio,
    has_audio_track: Option<bool>,
    native: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Audio {
    None,
    External,
    #[cfg(target_os = "macos")]
    Native,
}

impl Audio {
    pub fn native(self) -> bool {
        #[cfg(target_os = "macos")]
        {
            matches!(self, Self::Native)
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    pub fn backend(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::External => Some("ffmpeg"),
            #[cfg(target_os = "macos")]
            Self::Native => Some("avfoundation"),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Output {
    pub audio: Audio,
    pub has_audio_track: Option<bool>,
    pub width: u32,
    pub height: u32,
    pub milli_fps: u64,
    pub source_fps: Option<f64>,
    pub measured: bool,
    pub header_hint: bool,
    pub duration: Option<u64>,
    pub native: bool,
}

impl Output {
    pub fn fallback() -> Self {
        Self {
            width: 960,
            height: 540,
            milli_fps: 24_000,
            source_fps: None,
            audio: Audio::External,
            has_audio_track: None,
            measured: false,
            header_hint: false,
            duration: None,
            native: false,
        }
    }
    pub fn frame_bytes(self) -> usize {
        self.width as usize * self.height as usize * 4
    }
    pub fn filter(self, speed: u32) -> String {
        let Self {
            width: w,
            height: h,
            milli_fps: rate,
            measured,
            ..
        } = self;
        let size = if measured && !self.header_hint {
            format!("scale={w}:{h}")
        } else if self.header_hint {
            // Fit the decoded display aspect ratio, including non-square
            // pixels, into the hinted canvas. Both dimensions stay even.
            format!(
                "scale='max(2,trunc(min({w},{h}*dar)/2)*2)':'max(2,trunc(min({h},{w}/dar)/2)*2)',setsar=1,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2"
            )
        } else {
            format!(
                "scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2"
            )
        };
        format!(
            "fps={rate}/{}:start_time=0:eof_action=pass,{size},setsar=1,format=bgra",
            speed * 10
        )
    }
}

fn fraction(text: &str) -> Option<f64> {
    let (a, b) = text.split_once(['/', ':'])?;
    let value = a.parse::<u32>().ok()? as f64 / b.parse::<u32>().ok()? as f64;
    (value.is_finite() && value > 0.).then_some(value)
}

impl Source {
    fn parse(data: &[u8]) -> Option<Self> {
        let doc = serde_json::from_slice::<serde_json::Value>(data).ok()?;
        let streams = doc.get("streams")?.as_array()?;
        // AVFoundation returns one selected video plus a separate audio flag.
        // ffprobe returns all tracks. Match the decoder's V:0, excluding covers.
        let track = streams
            .iter()
            .find(|stream| {
                let disposition = &stream["disposition"];
                stream["codec_type"] == "video"
                    && ["attached_pic", "timed_thumbnails", "still_image"]
                        .iter()
                        .all(|&key| disposition[key] != 1 && disposition[key] != true)
            })
            .or_else(|| {
                streams
                    .first()
                    .filter(|s| streams.len() == 1 && s.get("codec_type").is_none())
            })?;
        let has_audio_track = doc["hasAudio"].as_bool().or_else(|| {
            if streams.iter().any(|s| s["codec_type"] == "audio") {
                return Some(true);
            }
            let complete = doc["format"]["nb_streams"].as_u64() == Some(streams.len() as u64);
            (complete
                && (streams.len() == 1 || streams.iter().all(|s| s["codec_type"].is_string())))
            .then_some(false)
        });
        let mut width = track["width"].as_u64()? as f64;
        let mut height = track["height"].as_u64()? as f64;
        if !(1.0..=65536.).contains(&width) || !(1.0..=65536.).contains(&height) {
            return None;
        }
        let aspect = track["sample_aspect_ratio"]
            .as_str()
            .and_then(fraction)
            .filter(|a| (0.01..=100.0).contains(a))
            .unwrap_or(1.);
        width *= aspect;
        let rotation = track["side_data_list"]
            .as_array()
            .and_then(|list| list.iter().find_map(|s| s["rotation"].as_i64()))
            .unwrap_or(0);
        if rotation.rem_euclid(180) == 90 {
            std::mem::swap(&mut width, &mut height);
        }
        let fps = ["avg_frame_rate", "r_frame_rate"]
            .into_iter()
            .find_map(|key| {
                track[key]
                    .as_str()
                    .and_then(fraction)
                    .filter(|f| (0.1..=1000.).contains(f))
            });
        let value = &doc["format"]["duration"];
        let duration = value
            .as_f64()
            .or_else(|| value.as_str()?.parse::<f64>().ok())
            .filter(|s| s.is_finite() && *s > 0.0 && *s <= i64::MAX as f64 / 1000.)
            .map(|s| (s * 1000.).round() as u64)
            .filter(|ms| *ms > 0);
        Some(Self {
            header_hint: false,
            width,
            height,
            fps,
            native: cfg!(target_os = "macos") && doc["videoUnsupported"] == false,
            duration,
            has_audio_track,
            audio: if has_audio_track == Some(false) {
                Audio::None
            } else {
                #[cfg(target_os = "macos")]
                if doc["audioUnsupported"] == false {
                    Audio::Native
                } else {
                    Audio::External
                }
                #[cfg(not(target_os = "macos"))]
                Audio::External
            },
        })
    }

    fn fit(self, request: &Request) -> Output {
        let (vw, vh) = request.viewport.unwrap_or((960, 960));
        let scale = (f64::from(vw.max(1)) / self.width)
            .min(f64::from(vh.max(1)) / self.height)
            .min(1920. / self.width.max(self.height))
            .min((2_073_600. / (self.width * self.height)).sqrt())
            .min(1.);
        let even = |v: f64| ((v * scale / 2.).round() as u32).max(1) * 2;
        Output {
            width: even(self.width),
            height: even(self.height),
            milli_fps: super::super::controls::output_rate(self.fps, request.speed),
            source_fps: self.fps,
            audio: self.audio,
            has_audio_track: self.has_audio_track,
            measured: true,
            header_hint: self.header_hint,
            duration: self.duration,
            native: self.native,
        }
    }
}

// A cache hit must refer to the open file, including after a rename or
// replacement at the same path. Never fall back to a path-only cache key.
pub(super) type Stamp = [u64; 7];

#[cfg(unix)]
pub(super) fn stamp(file: &File) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata().ok()?;
    Some([
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime() as u64,
        m.mtime_nsec() as u64,
        m.ctime() as u64,
        m.ctime_nsec() as u64,
    ])
}

#[cfg(windows)]
pub(super) fn stamp(file: &File) -> Option<Stamp> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_BASIC_INFO, FILE_ID_INFO, FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx,
    };
    let mut id = FILE_ID_INFO::default();
    let mut times = FILE_BASIC_INFO::default();
    let handle = file.as_raw_handle();
    // SAFETY: file owns the live handle and both output buffers have the
    // exact size and alignment of their respective information classes.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            std::ptr::from_mut(&mut id).cast(),
            std::mem::size_of_val(&id) as u32,
        ) != 0
            && GetFileInformationByHandleEx(
                handle,
                FileBasicInfo,
                std::ptr::from_mut(&mut times).cast(),
                std::mem::size_of_val(&times) as u32,
            ) != 0
    };
    let bytes = id.FileId.Identifier;
    if !ok || bytes == [0; 16] || times.ChangeTime == 0 {
        return None;
    }
    Some([
        id.VolumeSerialNumber,
        u64::from_le_bytes(bytes[..8].try_into().ok()?),
        u64::from_le_bytes(bytes[8..].try_into().ok()?),
        file.metadata().ok()?.len(),
        times.CreationTime as u64,
        times.LastWriteTime as u64,
        times.ChangeTime as u64,
    ])
}

#[derive(Default)]
pub(super) struct Cache {
    entry: Option<(Stamp, Option<Source>, Instant)>,
}
impl Cache {
    #[cfg(target_os = "macos")]
    pub(super) fn use_external_audio(&mut self) {
        if let Some((_, Some(source), _)) = &mut self.entry
            && matches!(source.audio, Audio::Native)
        {
            source.audio = Audio::External;
        }
    }
    #[cfg(target_os = "macos")]
    pub(super) fn use_external_video(&mut self) {
        if let Some((_, Some(source), _)) = &mut self.entry {
            source.native = false;
        }
    }
    pub fn output(
        &mut self,
        file: &mut File,
        mime: &str,
        request: &Request,
    ) -> vault::Result<Output> {
        let current = stamp(file);
        // Failed metadata reads should not permanently lock a long-lived
        // player to fallback resolution, or stall every consecutive seek.
        if let Some((id, source, checked)) = self.entry
            && current == Some(id)
            && (source.is_some_and(|s| !s.header_hint)
                || checked.elapsed() < Duration::from_secs(30))
        {
            return Ok(source.map_or_else(Output::fallback, |s| s.fit(request)));
        }
        let probed = probe(file, mime, request);
        let movie = matches!(mime, "video/mp4" | "video/quicktime" | "video/3gpp");
        // The child's duplicate shares our file position. Probe first, then
        // read bounded headers with absolute offsets before the final rewind.
        let layout =
            if !request.output.is_closed() && (movie || probed.is_none_or(|s| s.fps.is_none())) {
                vault::VideoGeometry::from_file(file, mime)
            } else {
                None
            };
        let mut source = match (probed, layout) {
            (Some(mut info), Some(layout)) => {
                // Use the same ISO track clock as the WebView2 transport.
                // Keep decoder metadata for a different selected track.
                if (info.width - layout.width).abs() < 1.
                    && (info.height - layout.height).abs() < 1.
                {
                    info.fps = layout.fps.or(info.fps);
                }
                Some(info)
            }
            (info, None) => info,
            (None, Some(layout)) => Some(Source {
                width: layout.width,
                height: layout.height,
                fps: layout.fps,
                duration: None,
                has_audio_track: layout.has_audio,
                audio: if layout.has_audio == Some(false) {
                    Audio::None
                } else {
                    Audio::External
                },
                native: false,
                header_hint: true,
            }),
        };
        if let Some(info) = source.as_mut()
            && info.duration.is_none()
            && !request.output.is_closed()
        {
            info.duration = vault::VideoGeometry::duration_ms(file, mime);
        }
        // try_clone shares the file offset with the probe. The child has been
        // reaped, including on cancellation, before FFmpeg inherits the handle.
        file.rewind().map_err(|e| e.to_string())?;
        if request.output.is_closed() {
            return Err(super::error_text::CANCELLED.into());
        }
        self.entry = current
            .filter(|id| stamp(file) == Some(*id))
            .map(|id| (id, source, Instant::now()));
        Ok(source.map_or_else(Output::fallback, |s| s.fit(request)))
    }
}

fn probe(file: &File, mime: &str, request: &Request) -> Option<Source> {
    #[cfg(target_os = "macos")]
    if std::env::var_os("CK_FFMPEG").is_none()
        && let Ok(cmd) = super::av::probe_command(mime)
        && let Some(mut source) = inspect(cmd, file, request)
    {
        // Video and audio use separate input handles. Keep native video
        // even when only the sound codec needs an external decoder.
        if matches!(source.audio, Audio::External) && super::executable().is_err() {
            source.audio = Audio::None;
        }
        return Some(source);
    }
    if request.output.is_closed() {
        return None;
    }
    let tool = if let Some(path) = std::env::var_os("CK_FFPROBE") {
        let path = std::path::PathBuf::from(path);
        if !path.is_absolute() || !path.is_file() {
            return None;
        }
        path
    } else {
        if std::env::var_os("CK_FFMPEG").is_some() {
            return None;
        }
        #[cfg(windows)]
        let path = super::system_tool("ffprobe.exe")?;
        #[cfg(not(windows))]
        let path = super::executable().ok()?.with_file_name("ffprobe");
        if !path.is_file() {
            return None;
        }
        path
    };
    let mut cmd = super::decoder_process(tool);
    cmd.env_remove("FFREPORT").args([
        "-v",
        "error",
        "-protocol_whitelist",
        "fd",
        "-f",
        super::container(mime).ok()?,
        "-show_entries",
        concat!(
            "stream=codec_type,width,height,sample_aspect_ratio,avg_frame_rate,r_frame_rate:",
            "stream_disposition=attached_pic,timed_thumbnails,still_image:",
            "stream_side_data=rotation:format=duration,nb_streams"
        ),
        "-of",
        "json=compact=1",
        "-i",
        "fd:",
    ]);
    inspect(cmd, file, request)
}

fn inspect(mut cmd: Command, file: &File, request: &Request) -> Option<Source> {
    let mut child = Decoder(
        cmd.stdin(Stdio::from(file.try_clone().ok()?))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?,
    );
    // A pipe can fill before the process exits, especially on Windows.
    // Read concurrently while the owning thread retains cancellation and timeout.
    const LIMIT: usize = 64 * 1024;
    let mut pipe = child.0.stdout.take()?.take((LIMIT + 1) as u64);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("video-metadata".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            if pipe.read_to_end(&mut bytes).is_ok() && bytes.len() <= LIMIT {
                let _ = tx.send(bytes);
            }
        })
        .ok()?;
    let start = Instant::now();
    let mut result = None;
    while !request.output.is_closed() && start.elapsed() < Duration::from_secs(3) {
        if result.is_none() {
            match rx.try_recv() {
                Ok(bytes) => result = Some(bytes),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return None,
                Err(std::sync::mpsc::TryRecvError::Empty) => (),
            }
        }
        if let Some(status) = child.0.try_wait().ok()? {
            if !status.success() {
                return None;
            }
            if let Some(bytes) = result {
                return Source::parse(&bytes);
            }
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    None
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn mac_track_fallback_is_independent_in_both_directions() {
        for (video, audio) in [(true, true), (true, false), (false, true), (false, false)] {
            let metadata = serde_json::json!({
                "streams":[{"width":1280,"height":720,"avg_frame_rate":"24/1"}],
                "hasAudio":true,
                "videoUnsupported":!video,
                "audioUnsupported":!audio,
                "format":{"duration":4.5}
            });
            let source = Source::parse(metadata.to_string().as_bytes()).unwrap();
            assert_eq!(source.native, video);
            assert_eq!(source.audio.native(), audio);
            let mut cache = Cache {
                entry: Some(([1; 7], Some(source), Instant::now())),
            };
            cache.use_external_video();
            let changed = cache.entry.unwrap().1.unwrap();
            assert!(!changed.native);
            assert_eq!(changed.audio.native(), audio);
            assert_eq!(changed.duration, Some(4500));
            cache.entry.as_mut().unwrap().1 = Some(source);
            cache.use_external_audio();
            let changed = cache.entry.unwrap().1.unwrap();
            assert_eq!(changed.native, video);
            assert!(!changed.audio.native());
        }
    }
}
