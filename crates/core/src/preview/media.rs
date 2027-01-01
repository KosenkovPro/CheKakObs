use super::PreviewTarget;
use crate::{LocalMedia, MediaTime, Result, Vault};

pub struct MediaPreview {
    pub path: String,
    pub video: bool,
    pub time: MediaTime,
    pub duration_ms: Option<u64>,
    pub bytes: u64,
    pub sample_rate: Option<u32>,
    pub peaks: Vec<f32>,
    pub waveform_ms: u64,
    // Preserve identity through the handoff to the optional frame decoder.
    video_source: Option<std::fs::File>,
}

impl Vault {
    /// Resolve a saved local tab from the current index only. A literal name
    /// can itself contain a '#' and must never be parsed as a link.
    pub fn page_preview_target(&self, state: &crate::PageState) -> Option<PreviewTarget> {
        let fragment = state.video_time.as_ref()?;
        if !state.valid(state.group) || !self.indexed_page_source(&state.target) {
            return None;
        }
        let path = state.target.clone();
        match self.local_media(&path)? {
            LocalMedia::Picture => Some(PreviewTarget::File(path, None)),
            LocalMedia::Audio | LocalMedia::Video => Some(PreviewTarget::Media(
                path,
                MediaTime::parse(&format!("video{fragment}")).ok()?,
            )),
            LocalMedia::Pdf => None,
        }
    }

    pub fn preview_media(
        &self,
        target: &PreviewTarget,
        cancel: impl Fn() -> bool,
    ) -> Option<Result<MediaPreview>> {
        let request = match target {
            PreviewTarget::Fragment(path, part)
                if matches!(
                    self.local_media(path),
                    Some(LocalMedia::Audio | LocalMedia::Video)
                ) =>
            {
                if !MediaTime::has_fragment(part) {
                    Err("Нет временного диапазона вложения".into())
                } else {
                    MediaTime::parse(part).map(|time| (path.clone(), time))
                }
            }
            PreviewTarget::Media(path, time) => {
                if matches!(
                    self.local_media(path),
                    Some(LocalMedia::Audio | LocalMedia::Video)
                ) {
                    Ok((path.clone(), *time))
                } else {
                    Err("Медиафайл недоступен".into())
                }
            }
            PreviewTarget::File(path, _)
                if matches!(
                    self.local_media(path),
                    Some(LocalMedia::Audio | LocalMedia::Video)
                ) =>
            {
                Ok((path.clone(), MediaTime::default()))
            }
            PreviewTarget::Link(from, link) => self
                .audio_target(from, link)
                .or_else(|| self.video_target(from, link))?
                .and_then(|path| Ok((path, MediaTime::parse(link)?))),
            _ => return None,
        };
        Some(request.and_then(|(path, time)| {
            if cancel() {
                return Err("Предпросмотр закрыт".into());
            }
            let video = self.has_video_track(&path)?;
            let mut data = MediaPreview {
                path,
                time,
                video,
                duration_ms: None,
                bytes: 0,
                sample_rate: None,
                peaks: Vec::new(),
                waveform_ms: 0,
                video_source: None,
            };
            if video {
                // Container duration can be an estimate. Never clamp the requested link to it.
                let (file, mime) = self.open_video_track(&data.path)?;
                #[cfg(unix)]
                let before = crate::access::change_stamp(&file)?;
                data.bytes = file.metadata().map_err(crate::err)?.len();
                data.video_source = file.try_clone().ok();
                data.duration_ms = Self::video_duration_from(file, &data.path, mime);
                #[cfg(unix)]
                if let Some(source) = data.video_source.as_ref()
                    && crate::access::change_stamp(source)? != before
                {
                    return Err("Видео изменилось во время чтения".into());
                }
            } else {
                // The decoder belongs exclusively to this background task.
                let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    data.waveform(self, &cancel)
                }));
                decoded.map_err(|_| "Не удалось прочитать аудиозапись".to_string())??;
            }
            if cancel() {
                return Err("Предпросмотр закрыт".into());
            }
            Ok(data)
        }))
    }
}

impl MediaPreview {
    pub fn take_video_source(&mut self) -> Option<std::fs::File> {
        self.video_source.take()
    }

    fn waveform(&mut self, v: &Vault, cancel: &impl Fn() -> bool) -> Result<()> {
        let mut audio = v.playback(&self.path)?;
        self.bytes = audio.source_bytes();
        let rate = audio.rate;
        let (start, end) = self.time.frames(rate, audio.frames)?;
        self.duration_ms = Some(u64::from(audio.frames) * 1000 / u64::from(rate));
        self.sample_rate = Some(rate);
        if cancel() {
            return Err("Предпросмотр закрыт".into());
        }
        audio.seek_frame(start)?;
        // A hover never scans a whole long recording. Preserve both channels,
        // including antiphase stereo that would vanish in a mono downmix.
        let count = (end - start).min(rate * 8);
        let mut peaks = vec![0f32; count.min(64) as usize];
        let mut read = 0;
        for i in 0..count {
            if i % 2048 == 0 && cancel() {
                return Err("Предпросмотр закрыт".into());
            }
            let Some([l, r]) = audio.next_stereo()? else {
                break;
            };
            let index = i as usize * peaks.len() / count as usize;
            peaks[index] = peaks[index].max(l.abs()).max(r.abs());
            read = i + 1;
        }
        if read == 0 {
            return Err("Нет аудиоданных".into());
        }
        peaks.truncate((read as usize * peaks.len()).div_ceil(count as usize));
        self.peaks = peaks;
        self.waveform_ms = u64::from(read) * 1000 / u64::from(rate);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn saved_page_preview_keeps_exact_path_and_explicit_range() {
        let dir = tempfile::tempdir().unwrap();
        for path in ["clip#1.webm", "cover#2.jpg", "sound.wav"] {
            fs::write(dir.path().join(path), []).unwrap();
        }
        let v = Vault::open(dir.path()).unwrap();
        let state = |name: &str, part: Option<&str>| crate::PageState {
            target: name.into(),
            video_time: part.map(str::to_owned),
            playback: None,
            window: None,
            selected: false,
            group: 2,
            pinned: true,
        };
        let time = MediaTime::parse("#t=1.125,2.25").unwrap();
        let fragment = time.fragment();
        for path in ["clip#1.webm", "sound.wav"] {
            assert_eq!(
                v.page_preview_target(&state(path, Some(&fragment))),
                Some(PreviewTarget::Media(path.into(), time))
            );
        }
        assert_eq!(
            v.page_preview_target(&state("cover#2.jpg", Some(""))),
            Some(PreviewTarget::File("cover#2.jpg".into(), None))
        );
        for page in [
            state("cover#2.jpg", Some(&fragment)),
            state("clip#1.webm", Some("#t=3,1")),
            state("missing.wav", Some("")),
            state("sound.wav", None),
            state("https://example.org/song.wav", None),
        ] {
            assert!(v.page_preview_target(&page).is_none());
        }
    }

    #[test]
    fn resolved_preview_uses_the_named_file_with_matching_fragment() {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["A", "B"] {
            let root = dir.path().join(folder);
            fs::create_dir(&root).unwrap();
            fs::write(root.join("note#1.md"), format!("# Part\n{folder}")).unwrap();
            fs::write(root.join("doc#1.pdf"), []).unwrap();
        }
        let v = Vault::open(dir.path()).unwrap();
        let target = PreviewTarget::Fragment("B/note#1.md".into(), "#Part".into());
        let excerpt = v.excerpt(&target).unwrap();
        assert_eq!(excerpt.path, "B/note#1.md");
        assert!(excerpt.text.contains('B'));
        let target = PreviewTarget::Fragment("B/doc#1.pdf".into(), "#page=3".into());
        let pdf = v.preview_pdf(&target).unwrap().unwrap();
        assert_eq!((pdf.path.as_str(), pdf.page), ("B/doc#1.pdf", 3));
    }

    #[test]
    fn waveform_respects_link_range_stereo_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("note.md"), "x").unwrap();
        let path = root.join("sound.wav");
        let mut writer = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 2,
                sample_rate: 8000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..80000 {
            let value: i16 = if (8000..16000).contains(&i) { 16384 } else { 0 };
            writer.write_sample(value).unwrap();
            writer.write_sample(-value).unwrap();
        }
        writer.finalize().unwrap();
        fs::copy(&path, root.join("sound#1.wav")).unwrap();
        let v = Vault::open(root).unwrap();
        let link = PreviewTarget::Link("note.md".into(), "sound.wav#t=1,2".into());
        let data = v.preview_media(&link, || false).unwrap().unwrap();
        assert_eq!(data.duration_ms, Some(10000));
        assert_eq!(data.waveform_ms, 1000);
        assert_eq!(data.peaks.len(), 64);
        assert!(data.peaks.iter().all(|v| (*v - 0.5).abs() < 0.001));
        let resolved = PreviewTarget::Fragment("sound#1.wav".into(), "#t=1,2".into());
        let exact = v.preview_media(&resolved, || false).unwrap().unwrap();
        assert_eq!(exact.path, "sound#1.wav");
        assert_eq!(exact.peaks, data.peaks);
        let literal = PreviewTarget::File("sound#1.wav".into(), None);
        let full = v.preview_media(&literal, || false).unwrap().unwrap();
        assert_eq!(full.waveform_ms, 8000);
        assert_eq!(full.peaks[0], 0.);
        assert!(v.preview_media(&literal, || true).unwrap().is_err());
        let outside = PreviewTarget::Media("sound.wav".into(), MediaTime::parse("#t=11").unwrap());
        assert!(v.preview_media(&outside, || false).unwrap().is_err());
    }

    #[test]
    fn media_preview_never_guesses_between_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("note.md"), "x").unwrap();
        for folder in ["A", "B"] {
            fs::create_dir(root.join(folder)).unwrap();
            fs::write(root.join(folder).join("clip.mp4"), folder).unwrap();
        }
        let v = Vault::open(root).unwrap();
        let link = PreviewTarget::Link("note.md".into(), "clip.mp4#t=2".into());
        assert!(v.preview_media(&link, || false).unwrap().is_err());
        let file = PreviewTarget::Media("B/clip.mp4".into(), MediaTime::parse("#t=2").unwrap());
        let mut data = v.preview_media(&file, || false).unwrap().unwrap();
        assert_eq!(data.path, "B/clip.mp4");
        let source = data.take_video_source().unwrap();
        assert!(data.take_video_source().is_none());
        let identity = same_file::Handle::from_file(source).unwrap();
        assert_eq!(
            identity,
            same_file::Handle::from_path(root.join("B/clip.mp4")).unwrap()
        );
        assert_eq!(data.time.milliseconds(), (2000, None));
        assert_eq!(data.duration_ms, None);
    }
}
