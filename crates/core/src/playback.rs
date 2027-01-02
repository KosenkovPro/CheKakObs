//! Streaming local audio. Seek positions use source PCM frames, not container ticks.
use super::*;
use same_file::Handle;
use std::{io::ErrorKind, sync::Arc, time::SystemTime};
use symphonia::{
    core::{
        audio::SampleBuffer,
        codecs::{CODEC_TYPE_FLAC, CODEC_TYPE_OPUS, CodecParameters, Decoder},
        errors::Error,
        formats::{FormatReader, SeekMode, SeekTo},
        io::MediaSourceStream,
        probe::Hint,
        units::TimeBase,
    },
    default::{get_codecs, get_probe},
};

#[derive(Clone, PartialEq, Eq)]
pub struct AudioVersion {
    file: Arc<Handle>,
    bytes: u64,
    modified: SystemTime,
}

/// A read-only resume hint. Live seeks still require the open AudioVersion handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioPosition {
    frame: u32,
    rate: u32,
    bytes: u64,
    modified: std::time::Duration,
}
impl AudioPosition {
    /// Only the frame may advance while a workspace preview is open.
    pub fn advanced_from(self, earlier: Self) -> bool {
        self.frame >= earlier.frame
            && Self {
                frame: earlier.frame,
                ..self
            } == earlier
    }
    pub fn frame(self) -> u32 {
        self.frame
    }
    pub fn rate(self) -> u32 {
        self.rate
    }
    pub fn milliseconds(self) -> u64 {
        u64::from(self.frame) * 1000 / u64::from(self.rate.max(1))
    }
    pub fn label(self) -> String {
        let at = self.milliseconds();
        format!("{}:{:02}.{:03}", at / 60000, at / 1000 % 60, at % 1000)
    }
    pub fn valid(self, time: MediaTime) -> bool {
        self.bytes > 0
            && (8000..=192000).contains(&self.rate)
            && time
                .frames(self.rate, u32::MAX)
                .is_ok_and(|(first, end)| self.frame > first && self.frame < end)
    }
    pub fn checked_frame(self, clip: &Playback, time: MediaTime) -> Result<u32> {
        if self.valid(time)
            && self.frame < clip.frames
            && clip.version.position(self.frame, clip.rate) == Some(self)
        {
            Ok(self.frame)
        } else {
            Err("Запись или фрагмент изменились · начните воспроизведение сначала".into())
        }
    }
}
impl AudioVersion {
    pub fn position(&self, frame: u32, rate: u32) -> Option<AudioPosition> {
        Some(AudioPosition {
            frame,
            rate,
            bytes: self.bytes,
            modified: self.modified.duration_since(SystemTime::UNIX_EPOCH).ok()?,
        })
    }
}

pub(super) fn audio_link(link: &str) -> Option<&str> {
    let path = crate::references::path_part(link).trim();
    if path.contains(':') || path.starts_with("//") {
        return None;
    }
    supported(
        &percent_encoding::percent_decode_str(path)
            .decode_utf8()
            .ok()?,
    )
    .then_some(path)
}

pub(super) fn supported(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, s)| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "wav" | "mp3" | "flac" | "ogg" | "opus" | "m4a" | "webm" | "3gp"
        )
    })
}

pub struct Playback {
    pub version: AudioVersion,
    pub rate: u32,
    pub frames: u32,
    track: u32,
    base: TimeBase,
    first: u64,
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    buffer: Vec<[f32; 2]>,
    offset: usize,
    position: u32,
    skip_to: Option<u32>,
    pre_skip: u32,
    gain: f32,
}
// RFC 7845 sections 4 and 5.1. Keep pre-skip on the source timeline
// so it also spans short packets, seeks into the lead-in and rewinds.
fn opus_header(params: &CodecParameters) -> Result<(u32, f32)> {
    let head = params
        .extra_data
        .as_deref()
        .filter(|h| h.len() >= 19 && h.starts_with(b"OpusHead") && h[8] < 16)
        .ok_or("Некорректный заголовок Opus")?;
    let channels = params
        .channels
        .map(|c| c.count())
        .or_else(|| params.channel_layout.map(|l| l.into_channels().count()));
    if !matches!(head[9], 1 | 2) || channels != Some(usize::from(head[9])) || head[18] != 0 {
        return Err("Для Opus поддерживаются моно и стерео со стандартной схемой каналов".into());
    }
    let skip = u16::from_le_bytes([head[10], head[11]]);
    let gain = i16::from_le_bytes([head[16], head[17]]);
    Ok((u32::from(skip), 10_f32.powf(f32::from(gain) / (20. * 256.))))
}

fn frames_for(base: TimeBase, ts: u64, rate: u32) -> u64 {
    let frames =
        u128::from(ts) * u128::from(base.numer) * u128::from(rate) / u128::from(base.denom);
    frames.try_into().unwrap_or(u64::MAX)
}
impl Vault {
    /// Best available container duration. Never use a track estimate to
    /// truncate playback: fragmented files may describe just one fragment.
    pub fn video_duration_ms(&self, path: &str) -> Option<u64> {
        let (file, mime) = self.video_source(path).ok()?;
        Self::video_duration_from(file, path, mime)
    }

    pub(crate) fn video_duration_from(mut file: fs::File, path: &str, mime: &str) -> Option<u64> {
        use std::io::Seek;
        let hint = crate::VideoGeometry::duration_ms(&mut file, mime);
        // Theora reports video time only. Keep the longer timeline if an
        // accompanying audio stream extends beyond the last video frame.
        if (mime != "video/ogg" && hint.is_some()) || file.rewind().is_err() {
            return hint;
        }
        // A malformed container can panic inside the demuxer. This optional
        // metadata probe owns a separate handle and shares no decoder state.
        std::panic::catch_unwind(move || {
            let mut hint = Hint::new();
            if let Some((_, ext)) = path.rsplit_once('.') {
                hint.with_extension(&ext.to_ascii_lowercase());
            }
            let source = MediaSourceStream::new(Box::new(file), Default::default());
            let format = get_probe()
                .format(&hint, source, &Default::default(), &Default::default())
                .ok()?
                .format;
            format
                .tracks()
                .iter()
                .filter_map(|track| {
                    let params = &track.codec_params;
                    let base = params.time_base?;
                    let ticks = params.n_frames?;
                    if base.denom == 0 || base.numer == 0 || ticks == u64::MAX {
                        return None;
                    }
                    let ms = frames_for(base, ticks, 1000);
                    (ms > 0 && ms < u64::MAX).then_some(ms)
                })
                .max()
        })
        .ok()
        .flatten()
        .max(hint)
    }

    pub fn playback(&self, path: &str) -> Result<Playback> {
        self.playback_at(path, None, 0)
    }
    pub fn playback_at(
        &self,
        path: &str,
        expected: Option<&AudioVersion>,
        frame: u32,
    ) -> Result<Playback> {
        if self.local_media(path) != Some(LocalMedia::Audio) {
            return Err("Недоступная запись".into());
        }
        let file_path = self.search_attachment(path)?;
        #[cfg(unix)]
        let file = access::pin_reference(&file_path)?;
        #[cfg(not(unix))]
        let file = fs::File::open(&file_path).map_err(err)?;
        let info = file.metadata().map_err(err)?;
        let version = AudioVersion {
            file: Arc::new(Handle::from_file(file.try_clone().map_err(err)?).map_err(err)?),
            modified: info.modified().map_err(err)?,
            bytes: info.len(),
        };
        if expected.is_some_and(|v| *v != version)
            || file_path.canonicalize().map_err(err)? != file_path
            || *version.file != Handle::from_path(&file_path).map_err(err)?
        {
            return Err("Аудиофайл изменился · откройте его снова".into());
        }
        let mut hint = Hint::new();
        if let Some((_, ext)) = path.rsplit_once('.') {
            hint.with_extension(&ext.to_ascii_lowercase());
        }
        let source = MediaSourceStream::new(Box::new(file), Default::default());
        let format = get_probe()
            .format(&hint, source, &Default::default(), &Default::default())
            .map_err(|e| format!("Не удалось открыть аудио · {e}"))?
            .format;
        let track = format
            .tracks()
            .iter()
            .find(|t| {
                t.codec_params.codec == CODEC_TYPE_OPUS
                    || get_codecs().get_codec(t.codec_params.codec).is_some()
            })
            .ok_or("Нет поддерживаемой аудиодорожки")?;
        let params = &track.codec_params;
        let opus = params.codec == CODEC_TYPE_OPUS;
        let (pre_skip, gain) = if opus { opus_header(params)? } else { (0, 1.) };
        let rate = if opus {
            Some(48_000)
        } else {
            params.sample_rate
        }
        .filter(|r| (8000..=192000).contains(r))
        .ok_or("Не поддерживается частота аудио")?;
        let base = params.time_base.unwrap_or(TimeBase::new(1, rate));
        if base.denom == 0 || base.numer == 0 {
            return Err("Некорректная шкала времени".into());
        }
        let frames = params
            .n_frames
            .map(|n| frames_for(base, n, rate))
            .and_then(|f| f.checked_sub(u64::from(pre_skip)))
            .and_then(|f| {
                f.checked_sub(if opus {
                    u64::from(params.padding.unwrap_or(0))
                } else {
                    0
                })
            })
            .and_then(|f| u32::try_from(f).ok())
            .filter(|&n| n > 0)
            .ok_or("Не удалось определить длительность аудиозаписи")?;
        let decoder: Box<dyn Decoder> = if opus {
            let mut input = params.clone();
            input.sample_rate = Some(rate);
            // The adapter would otherwise consume pre-skip again on the first packet.
            input.extra_data = None;
            Box::new(
                symphonia_adapter_libopus::OpusDecoder::try_new(&input, &Default::default())
                    .map_err(err)?,
            )
        } else {
            get_codecs()
                .make(params, &Default::default())
                .map_err(err)?
        };
        let mut playback = Playback {
            version,
            rate,
            frames,
            base,
            first: params.start_ts,
            track: track.id,
            format,
            decoder,
            buffer: vec![],
            offset: 0,
            position: 0,
            pre_skip,
            gain,
            skip_to: (pre_skip > 0).then_some(0),
        };
        if frame > 0 {
            playback.seek_frame(frame)?
        }
        if frame < frames && !playback.fill()? {
            return Err("Нет аудиоданных".into());
        }
        Ok(playback)
    }
}
impl Playback {
    pub(crate) fn source_bytes(&self) -> u64 {
        self.version.bytes
    }

    pub fn seek_frame(&mut self, frame: u32) -> Result<()> {
        if frame > self.frames {
            return Err("Позиция вне аудиозаписи".into());
        }
        if frame == self.position {
            return Ok(());
        }
        if frame < self.frames {
            // Decode a short lead-in for codecs with overlapping frames.
            let lead = frame.saturating_sub(self.rate);
            let ts = u64::from(lead) * u64::from(self.base.denom)
                / (u64::from(self.rate) * u64::from(self.base.numer));
            // The FLAC packet parser can retain EOF or buffered packets
            // across a seek to a frame boundary. Start a fresh demuxer on
            // the same pinned file, never on a newly resolved vault path.
            let flac = self
                .format
                .tracks()
                .iter()
                .any(|t| t.id == self.track && t.codec_params.codec == CODEC_TYPE_FLAC);
            if flac {
                use std::io::Seek;
                let mut file = self.version.file.as_file().try_clone().map_err(err)?;
                file.rewind().map_err(err)?;
                let source = MediaSourceStream::new(Box::new(file), Default::default());
                self.format = get_probe()
                    .format(
                        Hint::new().with_extension("flac"),
                        source,
                        &Default::default(),
                        &Default::default(),
                    )
                    .map_err(err)?
                    .format;
            }
            if !flac || ts != 0 {
                self.format
                    .seek(
                        SeekMode::Accurate,
                        SeekTo::TimeStamp {
                            ts: self.first.saturating_add(ts),
                            track_id: self.track,
                        },
                    )
                    .map_err(err)?;
            }
            self.decoder.reset();
        }
        self.skip_to = Some(frame);
        self.buffer.clear();
        self.offset = 0;
        self.position = frame;
        Ok(())
    }
    fn fill(&mut self) -> Result<bool> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(packet) => packet,
                Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => return Ok(false),
                Err(e) => return Err(err(e)),
            };
            if packet.track_id() != self.track {
                continue;
            }
            let decoded = self.decoder.decode(&packet).map_err(err)?;
            let spec = *decoded.spec();
            let channels = spec.channels.count();
            if !(1..=2).contains(&channels) || spec.rate != self.rate {
                return Err("Поддерживаются моно и стерео с постоянной частотой".into());
            }
            if decoded.frames() == 0 {
                continue;
            }
            let skip = self.skip_to.map_or(0, |frame| {
                (u64::from(frame) + u64::from(self.pre_skip)).saturating_sub(frames_for(
                    self.base,
                    packet.ts().saturating_sub(self.first),
                    self.rate,
                ))
            });
            if skip >= decoded.frames() as u64 {
                continue;
            }
            self.skip_to = None;
            let mut samples = SampleBuffer::<f32>::new(decoded.frames() as u64, spec);
            samples.copy_interleaved_ref(decoded);
            self.buffer.clear();
            for pair in samples.samples().chunks_exact(channels).skip(skip as usize) {
                let a = pair[0] * self.gain;
                let b = pair[channels - 1] * self.gain;
                if !a.is_finite() || !b.is_finite() {
                    return Err("Повреждён аудиокадр".into());
                }
                self.buffer.push([a.clamp(-1., 1.), b.clamp(-1., 1.)]);
            }
            self.offset = 0;
            return Ok(true);
        }
    }
    pub fn next_stereo(&mut self) -> Result<Option<[f32; 2]>> {
        if self.position >= self.frames || (self.offset == self.buffer.len() && !self.fill()?) {
            return Ok(None);
        }
        let sample = self.buffer[self.offset];
        self.offset += 1;
        self.position += 1;
        Ok(Some(sample))
    }
    pub fn next_mono(&mut self) -> Result<Option<f32>> {
        Ok(self.next_stereo()?.map(|[a, b]| (a + b) * 0.5))
    }
}
