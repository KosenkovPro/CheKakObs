//! Streaming local audio. Seek positions use source PCM frames, not container ticks.
use super::*;
use same_file::Handle;
use std::{io::ErrorKind, sync::Arc, time::SystemTime};
use symphonia::{
    core::{
        audio::SampleBuffer,
        codecs::Decoder,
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
            "wav" | "mp3" | "flac" | "ogg" | "m4a" | "webm" | "3gp"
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
        let (file, _) = self.video_source(path).ok()?;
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
            .find(|t| get_codecs().get_codec(t.codec_params.codec).is_some())
            .ok_or("Нет поддерживаемой аудиодорожки")?;
        let params = &track.codec_params;
        let rate = params
            .sample_rate
            .filter(|r| (8000..=192000).contains(r))
            .ok_or("Не поддерживается частота аудио")?;
        let base = params.time_base.unwrap_or(TimeBase::new(1, rate));
        if base.denom == 0 || base.numer == 0 {
            return Err("Некорректная шкала времени".into());
        }
        let frames = params
            .n_frames
            .map(|n| frames_for(base, n, rate))
            .and_then(|f| u32::try_from(f).ok())
            .filter(|&n| n > 0)
            .ok_or("Не удалось определить длительность аудиозаписи")?;
        let decoder = get_codecs()
            .make(params, &Default::default())
            .map_err(err)?;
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
            skip_to: None,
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
            self.format
                .seek(
                    SeekMode::Accurate,
                    SeekTo::TimeStamp {
                        ts: self.first.saturating_add(ts),
                        track_id: self.track,
                    },
                )
                .map_err(err)?;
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
                u64::from(frame).saturating_sub(frames_for(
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
                let a = pair[0];
                let b = pair[channels - 1];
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
