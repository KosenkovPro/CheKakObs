use super::*;
use std::io::{BufReader, BufWriter, Read};
use tempfile::NamedTempFile;

const MAX_BYTES: u64 = 2_000_000_000;
pub struct PreparedRecording {
    root: PathBuf,
    stamp: String,
    tmp: NamedTempFile,
}
pub struct Recording {
    writer: Option<hound::WavWriter<BufWriter<fs::File>>>,
    file: NamedTempFile,
    root: PathBuf,
    stamp: String,
    pub rate: u32,
    frames: u32,
    flushed: u32,
    _guard: fs::File,
}

impl Recording {
    pub fn push(&mut self, samples: &[i16]) -> Result<()> {
        if (self.frames as u64 + samples.len() as u64) * 2 > MAX_BYTES {
            return Err("Достигнут предел размера WAV".into());
        }
        let writer = self.writer.as_mut().ok_or("Запись остановлена")?;
        for &sample in samples {
            writer.write_sample(sample).map_err(err)?;
            self.frames += 1;
        }
        if self.frames - self.flushed >= self.rate {
            self.flush_fragment()?;
        }
        Ok(())
    }
    /// Update the WAV header when the microphone pauses between full seconds.
    pub fn flush_fragment(&mut self) -> Result<()> {
        if self.flushed != self.frames {
            self.writer
                .as_mut()
                .ok_or("Запись остановлена")?
                .flush()
                .map_err(err)?;
            self.flushed = self.frames;
        }
        Ok(())
    }
    pub fn seconds(&self) -> u32 {
        self.frames / self.rate
    }
    pub fn is_empty(&self) -> bool {
        self.frames == 0
    }
    fn seal(&mut self) -> Result<()> {
        if self.is_empty() {
            return Err("Нет аудиоданных".into());
        }
        if let Some(writer) = &mut self.writer {
            writer.flush().map_err(err)?;
        }
        if let Some(writer) = self.writer.take() {
            writer.finalize().map_err(err)?;
        }
        sync_file(self.file.as_file())?;
        let reader =
            hound::WavReader::new(BufReader::new(self.file.reopen().map_err(err)?)).map_err(err)?;
        if reader.len() != self.frames || reader.spec().sample_rate != self.rate {
            return Err("Не удалось проверить WAV".into());
        }
        Ok(())
    }
}

impl Vault {
    pub fn start_recording(&self, rate: u32) -> Result<Recording> {
        if !(8000..=192000).contains(&rate) {
            return Err("Неподдерживаемая частота записи".into());
        }
        let home = self.state_dir("recordings", &self.root)?;
        let guard = Self::writer(&home)?;
        let stamp = templates::format_at(templates::now()?, "YYYYMMDDHHmmss")?;
        let file = tempfile::Builder::new()
            .prefix(&format!("draft-{stamp}-"))
            .suffix(".wav")
            .tempfile_in(&home)
            .map_err(err)?;
        let writer = hound::WavWriter::new(
            BufWriter::new(file.reopen().map_err(err)?),
            hound::WavSpec {
                channels: 1,
                sample_rate: rate,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .map_err(err)?;
        Ok(Recording {
            writer: Some(writer),
            file,
            root: self.root.clone(),
            stamp,
            _guard: guard,
            rate,
            frames: 0,
            flushed: 0,
        })
    }
    /// A killed process leaves a draft in the per-vault profile. Use the last
    /// checkpointed PCM length, ignoring any uncommitted tail.
    pub fn recover_recording(&self) -> Result<Recording> {
        let dir = self.state_dir("recordings", &self.root)?;
        let none = "Нет завершённых фрагментов для восстановления";
        if !dir.try_exists().map_err(err)? {
            return Err(none.into());
        }
        let guard = Self::writer(&dir)?;
        let mut candidates = Vec::new();
        for entry in fs::read_dir(&dir).map_err(err)? {
            let entry = entry.map_err(err)?;
            if !entry.file_type().map_err(err)?.is_file() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some((stamp, random)) = name
                .strip_prefix("draft-")
                .and_then(|s| s.strip_suffix(".wav"))
                .and_then(|s| s.split_once('-'))
            else {
                continue;
            };
            if stamp.len() != 14
                || !stamp.bytes().all(|c| c.is_ascii_digit())
                || random.len() != 6
                || !random.bytes().all(|c| c.is_ascii_alphanumeric())
            {
                continue;
            }
            candidates.push((stamp.to_owned(), entry.path()));
        }
        candidates.sort_unstable();
        for (stamp, path) in candidates.into_iter().rev() {
            if path.canonicalize().map_err(err)? != path {
                continue;
            }
            let mut f = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .map_err(err)?;
            let mut header = [0u8; 44];
            if f.read_exact(&mut header).is_err() {
                continue;
            }
            if &header[0..4] != b"RIFF"
                || &header[8..16] != b"WAVEfmt "
                || &header[36..40] != b"data"
                || header[16..24] != [16, 0, 0, 0, 1, 0, 1, 0]
                || header[32..36] != [2, 0, 16, 0]
            {
                continue;
            }
            let rate = u32::from_le_bytes(header[24..28].try_into().unwrap());
            let bytes = u32::from_le_bytes(header[40..44].try_into().unwrap());
            if !(8000..=192000).contains(&rate)
                || bytes == 0
                || bytes % 2 != 0
                || bytes as u64 > MAX_BYTES
                || bytes as u64 + 44 > f.metadata().map_err(err)?.len()
            {
                continue;
            }
            if u32::from_le_bytes(header[4..8].try_into().unwrap()) != bytes + 36
                || u32::from_le_bytes(header[28..32].try_into().unwrap()) != rate * 2
            {
                continue;
            }
            let file =
                NamedTempFile::from_parts(f, tempfile::TempPath::try_from_path(path).map_err(err)?);
            return Ok(Recording {
                writer: None,
                file,
                root: self.root.clone(),
                stamp,
                rate,
                frames: bytes / 2,
                flushed: bytes / 2,
                _guard: guard,
            });
        }
        Err(none.into())
    }
    pub fn audio_target(&self, from: &str, link: &str) -> Option<Result<String>> {
        self.attachment_target(from, playback::audio_link(link)?)
    }
    pub fn check_recording_target(&self, path: &str, rev: &str) -> Result<()> {
        let note = self.read(path)?;
        if note.rev != rev {
            return Err("Заметка изменилась. Проверьте её перед вставкой записи".into());
        }
        access::writable(&self.checked(path)?)?;
        templates::check_body_position(&note.text, note.text.len())?;
        let probe = format!("{}\n\n![[audio.wav]]", note.text);
        if !references::mask_code(&probe).ends_with("![[audio.wav]]") {
            return Err("Закройте блок кода перед вставкой аудио".into());
        }
        Ok(())
    }
    pub fn publish_recording(&mut self, recording: &mut Recording) -> Result<String> {
        let prepared = self.prepare_recording(recording)?;
        self.commit_recording(prepared)
    }
    pub fn prepare_recording(&self, recording: &mut Recording) -> Result<PreparedRecording> {
        if self.root != recording.root || self.root.canonicalize().map_err(err)? != self.root {
            return Err("Хранилище изменилось".into());
        }
        recording.seal()?;
        let expected = 44 + u64::from(recording.frames) * 2;
        let mut src = recording.file.reopen().map_err(err)?.take(expected);
        let mut tmp = NamedTempFile::new_in(&self.root).map_err(err)?;
        let mut hash = blake3::Hasher::new();
        let mut buf = vec![0; 65536];
        loop {
            let n = src.read(&mut buf).map_err(err)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            write_bytes(&mut tmp, &buf[..n])?;
        }
        if src.limit() != 0 {
            return Err("Неполная аудиозапись".into());
        }
        sync_file(tmp.as_file())?;
        let mut check = blake3::Hasher::new();
        check
            .update_reader(tmp.reopen().map_err(err)?)
            .map_err(err)?;
        if check.finalize() != hash.finalize() {
            return Err("Копия аудиозаписи не совпадает с исходником".into());
        }
        Ok(PreparedRecording {
            root: self.root.clone(),
            stamp: recording.stamp.clone(),
            tmp,
        })
    }
    pub fn commit_recording(&mut self, prepared: PreparedRecording) -> Result<String> {
        self.commit_recording_in(prepared, "/", None)
            .map(|(name, _)| name)
    }
    pub fn commit_recording_in(
        &mut self,
        prepared: PreparedRecording,
        rule: &str,
        source: Option<(&str, LinkFormat)>,
    ) -> Result<(String, String)> {
        let PreparedRecording { root, stamp, tmp } = prepared;
        if self.root != root || self.root.canonicalize().map_err(err)? != root {
            return Err("Хранилище изменилось".into());
        }
        // Reopening verifies the temporary path still refers to our file.
        tmp.reopen().map_err(err)?;
        self.publish_attachment(tmp, &format!("Запись {stamp}"), "wav", rule, source)
    }
}

pub fn audio_embed(text: &str, name: &str) -> String {
    recording_embed(text, &format!("[[{name}]]"))
}
pub fn recording_embed(text: &str, link: &str) -> String {
    let gap = if text.is_empty() || text.ends_with("\n\n") {
        ""
    } else if text.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    format!("{gap}!{link}\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("А.md"),
            "\u{feff}---\r\nid: 007\r\n---\r\nПривет",
        )
        .unwrap();
        let v = Vault::open(dir.path()).unwrap();
        (dir, v)
    }
    #[test]
    fn exact_media_and_seek_stereo() {
        let (dir, _) = sample();
        let root = dir.path();
        fs::create_dir(root.join("A")).unwrap();
        let path = "A/Звук #2.WAV";
        let mut writer = hound::WavWriter::create(
            root.join(path),
            hound::WavSpec {
                channels: 2,
                sample_rate: 44100,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for s in [16384i16, -16384, 8192, -8192, 0, 4096] {
            writer.write_sample(s).unwrap()
        }
        writer.finalize().unwrap();
        let original = fs::read(root.join(path)).unwrap();
        for p in ["Звук #2.WAV", "A/Изо%20#2.PNG", "A/Клип.mp4"] {
            fs::write(root.join(p), b"invalid").unwrap()
        }
        let v = Vault::open(root).unwrap();
        assert_eq!(v.local_media(path), Some(LocalMedia::Audio));
        assert_eq!(v.local_media("A/Изо%20#2.PNG"), Some(LocalMedia::Picture));
        assert_eq!(v.local_media("A/Изо #2.PNG"), None);
        assert_eq!(v.local_media("A/Клип.mp4"), Some(LocalMedia::Video));
        assert_eq!(v.local_media("../A/Звук #2.WAV"), None);
        assert_eq!(
            v.audio_target("А.md", "A/Звук%20%232%2EWAV")
                .unwrap()
                .unwrap(),
            path
        );
        assert!(v.playback("Звук #2.WAV").is_err());
        let mut audio = v.playback(path).unwrap();
        assert_eq!(audio.frames, 3);
        audio.seek_frame(2).unwrap();
        assert_eq!(audio.next_stereo().unwrap(), Some([0., 0.125]));
        assert_eq!(audio.next_stereo().unwrap(), None);
        audio.seek_frame(0).unwrap();
        assert_eq!(audio.next_stereo().unwrap(), Some([0.5, -0.5]));
        assert!(audio.seek_frame(4).is_err());
        assert_eq!(audio.next_stereo().unwrap(), Some([0.25, -0.25]));
        assert_eq!(fs::read(root.join(path)).unwrap(), original);
    }
    #[test]
    fn wav_roundtrip_embed_and_remove_link() {
        let (d, mut v) = sample();
        let n = v.read("А.md").unwrap();
        v.check_recording_target(&n.path, &n.rev).unwrap();
        let mut audio = v.start_recording(16000).unwrap();
        audio.push(&[0, -32768, 16384, 0]).unwrap();
        let name = v.publish_recording(&mut audio).unwrap();
        let path = d.path().join(&name);
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[..4], b"RIFF");
        let mut wav = v.playback(&name).unwrap();
        assert_eq!(wav.frames, 4);
        assert_eq!(wav.rate, 16000);
        for value in [0., -1., 0.5, 0.] {
            assert_eq!(wav.next_mono().unwrap(), Some(value))
        }
        assert_eq!(wav.next_mono().unwrap(), None);
        let text = format!("{}{}", n.text, audio_embed(&n.text, &name));
        let rev = v.save(&n.path, &n.rev, &text).unwrap();
        assert_eq!(
            fs::read_to_string(d.path().join(&n.path)).unwrap(),
            format!("\u{feff}---\r\nid: 007\r\n---\r\nПривет\r\n\r\n![[{name}]]\r\n")
        );
        let page = v.reading_page(&n.path, None).unwrap();
        assert!(page.lines.iter().any(|l| l.text == format!("▶  {name}")
            && matches!(l.spans.first(),Some((_,Inline::Link{target,..})) if target==&name)));
        v.save(&n.path, &rev, &n.text).unwrap();
        assert_eq!(fs::read(path).unwrap(), bytes);
        assert!(Vault::open(d.path()).unwrap().playback(&name).is_ok());
    }
    #[test]
    fn cancel_empty_retry_and_collision() {
        let (d, mut v) = sample();
        let mut a = v.start_recording(8000).unwrap();
        assert!(v.publish_recording(&mut a).is_err());
        let tmp = a.file.path().to_owned();
        a.push(&vec![3; 8000]).unwrap();
        assert_eq!(a.seconds(), 1);
        drop(a);
        assert!(!tmp.exists());
        let mut a = v.start_recording(8000).unwrap();
        a.push(&[9, 15]).unwrap();
        let (_other, mut v2) = sample();
        assert!(v2.publish_recording(&mut a).is_err());
        WRITE_LIMIT.set(7);
        let full = v.publish_recording(&mut a);
        WRITE_LIMIT.set(usize::MAX);
        assert!(full.is_err());
        FAIL_SYNC.set(Some(1));
        assert!(v.publish_recording(&mut a).is_err());
        assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
        let old = d.path().join(format!("Запись {}.wav", a.stamp));
        fs::write(&old, b"existing").unwrap();
        let first = d.path().join(format!("Запись {} 1.wav", a.stamp));
        fs::write(&first, b"first").unwrap();
        let name = v.publish_recording(&mut a).unwrap();
        assert_eq!(fs::read(old).unwrap(), b"existing");
        assert_eq!(fs::read(first).unwrap(), b"first");
        assert!(name.ends_with(" 2.wav"));
        assert_eq!(v.playback(&name).unwrap().frames, 2);
    }
    #[test]
    fn short_pause_updates_header_without_padding_or_closing_writer() {
        let (_d, v) = sample();
        let mut clip = v.start_recording(8000).unwrap();
        clip.push(&[1, 2, 3]).unwrap();
        clip.flush_fragment().unwrap();
        clip.flush_fragment().unwrap();
        assert_eq!(
            hound::WavReader::open(clip.file.path()).unwrap().duration(),
            3
        );
        clip.push(&[-4, -5]).unwrap();
        clip.flush_fragment().unwrap();
        let mut reader = hound::WavReader::open(clip.file.path()).unwrap();
        let samples = reader
            .samples::<i16>()
            .map(|s| s.unwrap())
            .collect::<Vec<_>>();
        assert_eq!(samples, [1, 2, 3, -4, -5]);
    }

    #[test]
    fn recover_interrupted_capture() {
        if let Some(dir) = std::env::var_os("CK_AUDIO_TEST_CHILD") {
            let v = Vault::open(std::path::Path::new(&dir)).unwrap();
            let mut a = v.start_recording(8000).unwrap();
            a.push(&vec![4096; 16000]).unwrap();
            a.push(&[9; 5000]).unwrap();
            std::process::exit(53)
        }
        let (d, mut v) = sample();
        assert!(v.recover_recording().is_err());
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "audio::tests::recover_interrupted_capture"])
            .env("CK_AUDIO_TEST_CHILD", d.path())
            .status()
            .unwrap();
        assert_eq!(child.code(), Some(53));
        let mut pending = v.recover_recording().unwrap();
        assert_eq!(pending.seconds(), 2);
        assert!(v.recover_recording().is_err());
        let path = v.publish_recording(&mut pending).unwrap();
        drop(pending);
        assert_eq!(fs::metadata(d.path().join(&path)).unwrap().len(), 32044);
        assert_eq!(v.playback(&path).unwrap().frames, 16000);
        assert!(v.recover_recording().is_err());
    }
    #[test]
    fn unsafe_or_stale_target() {
        let (d, v) = sample();
        let first = v.read("А.md").unwrap();
        for text in ["---\nkey: 1", "~~~rust\nlet a=1;"] {
            fs::write(d.path().join("А.md"), text).unwrap();
            let n = v.read("А.md").unwrap();
            assert!(v.check_recording_target("А.md", &n.rev).is_err());
            assert!(v.check_recording_target("А.md", &first.rev).is_err());
        }
        assert!(v.playback("../x.wav").is_err());
        assert!(v.start_recording(0).is_err());
    }
}
