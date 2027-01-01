//! Bounded layout hints for a decoder without its own metadata probe.
//! Read only track headers and timing tables, never sample data or external references.
use super::{atom, bytes, element};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoGeometry {
    pub width: f64,
    pub height: f64,
    pub fps: Option<f64>,
    /// None when the track list is incomplete or a stream is unrecognized.
    pub has_audio: Option<bool>,
}

mod ogg;

type Span = Range<u64>;

struct Headers<R> {
    input: R,
    remaining: usize,
}

impl VideoGeometry {
    /// Caller supplies the already verified file and rewinds before decoding.
    pub fn from_file(file: &mut std::fs::File, mime: &str) -> Option<Self> {
        let end = file.metadata().ok()?.len();
        let mut headers = Headers {
            input: BufReader::with_capacity(1024, file),
            remaining: 4096,
        };
        match mime {
            "video/mp4" | "video/quicktime" | "video/3gpp" => headers.movie(0..end),
            "video/webm" | "video/x-matroska" => headers.matroska(0..end),
            "video/ogg" => headers.ogg(end),
            _ => None,
        }
    }

    /// Read the presentation timeline independently of track codec support.
    /// This shares the caller's file position, like from_file.
    pub fn duration_ms(file: &mut std::fs::File, mime: &str) -> Option<u64> {
        let end = file.metadata().ok()?.len();
        let mut headers = Headers {
            input: BufReader::with_capacity(1024, file),
            remaining: 512,
        };
        match mime {
            "video/mp4" | "video/quicktime" | "video/3gpp" => headers.movie_duration(0..end),
            "video/webm" | "video/x-matroska" => headers.segment_duration(0..end),
            "video/ogg" => headers.ogg_duration(end),
            _ => None,
        }
    }

    fn new(width: f64, height: f64, fps: Option<f64>) -> Option<Self> {
        if !(1.0..=65536.).contains(&width) || !(1.0..=65536.).contains(&height) {
            return None;
        }
        Some(Self {
            width,
            height,
            has_audio: None,
            fps: fps.filter(|f| (0.1..=1000.).contains(f)),
        })
    }
}

impl<R: Read + Seek> Headers<R> {
    fn seek(&mut self, pos: u64) -> Option<()> {
        self.remaining = self.remaining.checked_sub(1)?;
        self.input.seek(SeekFrom::Start(pos)).ok()?;
        Some(())
    }

    fn field<const N: usize>(&mut self, body: &Span, offset: u64) -> Option<[u8; N]> {
        let start = body.start.checked_add(offset)?;
        if body.end.checked_sub(start)? < N as u64 {
            return None;
        }
        self.seek(start)?;
        bytes(&mut self.input)
    }

    fn word(&mut self, body: &Span, offset: u64) -> Option<u32> {
        Some(u32::from_be_bytes(self.field(body, offset)?))
    }

    fn find_atom(&mut self, parent: &mut Span, key: &[u8; 4]) -> Option<Span> {
        while !parent.is_empty() {
            self.seek(parent.start)?;
            let (kind, body) = atom(&mut self.input, parent.start, parent.end)?;
            parent.start = body.end;
            if &kind == key {
                return Some(body);
            }
        }
        None
    }

    fn movie_duration(&mut self, mut root: Span) -> Option<u64> {
        let mut movie = self.find_atom(&mut root, b"moov")?;
        let header = self.find_atom(&mut movie, b"mvhd")?;
        // ISO/IEC 14496-12 MovieHeaderBox. The movie clock includes edit
        // lists. A single track's sample count is not the movie duration.
        let (scale, ticks) = self.clock(&header)?;
        let scale = u128::from(scale);
        let ms = (u128::from(ticks) * 1000 + scale / 2) / scale;
        (ms > 0 && ms <= i64::MAX as u128).then_some(ms as u64)
    }

    // Movie and media headers share the versioned time fields, but use
    // different clocks. Keep the track's timescale for its frame rate.
    fn clock(&mut self, header: &Span) -> Option<(u32, u64)> {
        let (scale, ticks) = match self.field::<1>(header, 0)?[0] {
            0 => {
                let ticks = self.word(header, 16)?;
                if ticks == u32::MAX {
                    return None;
                }
                (self.word(header, 12)?, u64::from(ticks))
            }
            1 => (
                self.word(header, 20)?,
                u64::from_be_bytes(self.field(header, 24)?),
            ),
            _ => return None,
        };
        (ticks != 0 && ticks != u64::MAX && scale != 0).then_some((scale, ticks))
    }

    fn movie(&mut self, mut root: Span) -> Option<VideoGeometry> {
        let mut movie = self.find_atom(&mut root, b"moov")?;
        let mut layout = None;
        let mut audio = Some(false);
        let mut multiple_video = false;
        while let Some(track) = self.find_atom(&mut movie, b"trak") {
            let media = self.find_atom(&mut track.clone(), b"mdia")?;
            let handler = self.find_atom(&mut media.clone(), b"hdlr")?;
            match &self.field::<4>(&handler, 8)? {
                b"soun" => audio = Some(true),
                b"vide" if layout.is_none() => layout = Some(self.movie_video(track, media)?),
                b"vide" => multiple_video = true,
                _ if audio != Some(true) => audio = None,
                _ => {}
            }
        }
        let mut layout = layout?;
        // The system player can select a different track (for example
        // when the first one is an attached picture or a thumbnail).
        if multiple_video || !movie.is_empty() {
            layout.fps = None;
        }
        if movie.is_empty() || audio == Some(true) {
            layout.has_audio = audio;
        }
        Some(layout)
    }

    fn movie_video(&mut self, mut track: Span, media: Span) -> Option<VideoGeometry> {
        let header = self.find_atom(&mut track, b"tkhd")?;
        let matrix = match self.field::<1>(&header, 0)?[0] {
            0 => 40,
            1 => 52,
            _ => return None,
        };
        let mut width = f64::from(self.word(&header, matrix + 36)?) / 65536.;
        let mut height = f64::from(self.word(&header, matrix + 40)?) / 65536.;
        let a = self.word(&header, matrix)?;
        let b = self.word(&header, matrix + 4)?;
        let c = self.word(&header, matrix + 12)?;
        let d = self.word(&header, matrix + 16)?;
        if a == 0 && d == 0 && b != 0 && c != 0 {
            std::mem::swap(&mut width, &mut height);
        } else if b != 0 || c != 0 || a == 0 || d == 0 {
            return None;
        }
        VideoGeometry::new(width, height, self.movie_rate(media))
    }

    fn movie_rate(&mut self, mut media: Span) -> Option<f64> {
        let timing = self.find_atom(&mut media.clone(), b"mdhd")?;
        let mut info = self.find_atom(&mut media, b"minf")?;
        let table = self.find_atom(&mut info, b"stbl")?;
        let times = self.find_atom(&mut table.clone(), b"stts")?;
        let count = self.word(&times, 4)?;
        if self.word(&times, 0)? != 0
            || count == 0
            || times.end - times.start < 8 + u64::from(count) * 8
        {
            return None;
        }
        if count > 1024 {
            // Long VFR streams can have one timing run per frame. Read only the
            // sample count and media duration, never the per-sample sizes.
            let (scale, ticks) = self.clock(&timing)?;
            let samples = self.sample_count(table)?;
            return (samples >= count)
                .then(|| f64::from(scale) * f64::from(samples) / ticks as f64);
        }
        let offset = match self.field::<1>(&timing, 0)?[0] {
            0 => 12,
            1 => 20,
            _ => return None,
        };
        let scale = self.word(&timing, offset)?;
        self.seek(times.start + 8)?;
        let (mut samples, mut ticks) = (0u64, 0u64);
        for _ in 0..count {
            let n = u64::from(u32::from_be_bytes(bytes(&mut self.input)?));
            let delta = u64::from(u32::from_be_bytes(bytes(&mut self.input)?));
            samples += n;
            ticks = ticks.checked_add(n * delta)?;
        }
        (ticks != 0).then(|| f64::from(scale) * samples as f64 / ticks as f64)
    }

    fn sample_count(&mut self, mut table: Span) -> Option<u32> {
        // ISO/IEC 14496-12 §8.7.3. The boxes are mutually exclusive.
        let mut result = None;
        while !table.is_empty() {
            self.seek(table.start)?;
            let (kind, body) = atom(&mut self.input, table.start, table.end)?;
            table.start = body.end;
            if !matches!(&kind, b"stsz" | b"stz2") {
                continue;
            }
            if result.is_some() || self.word(&body, 0)? != 0 {
                return None;
            }
            let count = self.word(&body, 8)?;
            let field = self.word(&body, 4)?;
            let bits = match (&kind, field) {
                (b"stsz", 0) => 32,
                (b"stsz", _) => 0,
                (b"stz2", 4 | 8 | 16) => field,
                _ => return None,
            };
            let length = (u64::from(count) * u64::from(bits)).div_ceil(8);
            if count == 0 || body.end - body.start < 12 + length {
                return None;
            }
            result = Some(count);
        }
        result
    }

    fn find_element(&mut self, parent: &mut Span, key: u64) -> Option<Span> {
        while !parent.is_empty() {
            self.seek(parent.start)?;
            let (kind, body) = element(&mut self.input, parent.start, parent.end)?;
            parent.start = body.end;
            if kind == key {
                return Some(body);
            }
        }
        None
    }

    fn uint(&mut self, mut parent: Span, key: u64) -> Option<u64> {
        let body = self.find_element(&mut parent, key)?;
        self.unsigned(body)
    }

    fn unsigned(&mut self, body: Span) -> Option<u64> {
        let n = usize::try_from(body.end - body.start).ok()?;
        if !(1..=8).contains(&n) {
            return None;
        }
        self.seek(body.start)?;
        let mut value = [0; 8];
        self.input.read_exact(&mut value[8 - n..]).ok()?;
        Some(u64::from_be_bytes(value))
    }

    fn segment_duration(&mut self, mut root: Span) -> Option<u64> {
        let mut segment = self.find_element(&mut root, 0x18538067)?;
        let mut info = self.find_element(&mut segment, 0x1549a966)?;
        let mut ticks = None;
        let mut scale = None;
        // Info fields may appear in either order. Only an absent scale
        // receives the Matroska default. Reject malformed or repeated fields.
        while !info.is_empty() {
            self.seek(info.start)?;
            let (id, body) = element(&mut self.input, info.start, info.end)?;
            info.start = body.end;
            match id {
                0x4489 if ticks.is_none() => {
                    ticks = Some(match body.end - body.start {
                        4 => f64::from(f32::from_be_bytes(self.field(&body, 0)?)),
                        8 => f64::from_be_bytes(self.field(&body, 0)?),
                        _ => return None,
                    });
                }
                0x2ad7b1 if scale.is_none() => {
                    scale = Some(self.unsigned(body)?);
                }
                0x4489 | 0x2ad7b1 => return None,
                _ => {}
            }
        }
        let ms = (ticks? * scale.unwrap_or(1_000_000) as f64 / 1e6).round();
        (ms >= 1. && ms < i64::MAX as f64).then_some(ms as u64)
    }

    fn matroska(&mut self, mut root: Span) -> Option<VideoGeometry> {
        let mut segment = self.find_element(&mut root, 0x18538067)?;
        let mut tracks = self.find_element(&mut segment, 0x1654ae6b)?;
        let mut layout = None;
        let mut audio = Some(false);
        while let Some(track) = self.find_element(&mut tracks, 0xae) {
            match self.uint(track.clone(), 0x83)? {
                1 if layout.is_none() => layout = Some(self.matroska_video(track)?),
                2 => audio = Some(true),
                1 | 3 | 16 | 17 | 18 | 32 | 33 => {}
                _ if audio != Some(true) => audio = None,
                _ => {}
            }
        }
        let mut layout = layout?;
        if tracks.is_empty() || audio == Some(true) {
            layout.has_audio = audio;
        }
        Some(layout)
    }

    fn matroska_video(&mut self, track: Span) -> Option<VideoGeometry> {
        let video = self.find_element(&mut track.clone(), 0xe0)?;
        let mut width = self.uint(video.clone(), 0xb0)?;
        let mut height = self.uint(video.clone(), 0xba)?;
        if self.uint(video.clone(), 0x54b2).unwrap_or(0) == 0 {
            width = self.uint(video.clone(), 0x54b0).unwrap_or(width);
            height = self.uint(video, 0x54ba).unwrap_or(height);
        }
        let fps = self.uint(track, 0x23e383).map(|ns| 1e9 / ns as f64);
        VideoGeometry::new(width as f64, height as f64, fps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn boxed(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let size = (body.len() as u32 + 8).to_be_bytes();
        [size.as_slice(), name, body].concat()
    }

    fn header(data: &[u8]) -> Headers<Cursor<&[u8]>> {
        Headers {
            input: Cursor::new(data),
            remaining: 4096,
        }
    }

    #[test]
    fn movie_clock_handles_both_versions_and_unknown_durations() {
        let duration = |version: u8, scale: u32, ticks: u64| {
            let mut fields = vec![0; if version == 0 { 12 } else { 20 }];
            fields[0] = version;
            fields.extend(scale.to_be_bytes());
            if version == 0 {
                fields.extend((ticks as u32).to_be_bytes());
            } else {
                fields.extend(ticks.to_be_bytes());
            }
            let data = [
                boxed(b"mdat", b"ignored"),
                boxed(b"moov", &boxed(b"mvhd", &fields)),
            ]
            .concat();
            header(&data).movie_duration(0..data.len() as u64)
        };
        assert_eq!(duration(0, 600, 901), Some(1502));
        assert_eq!(duration(1, 90_000, 5_400_000_000), Some(60_000_000));
        assert_eq!(duration(0, 1000, u32::MAX.into()), None);
        assert_eq!(duration(1, 1000, u64::MAX), None);
        assert_eq!(duration(0, 0, 12), None);
        assert_eq!(duration(1, 1, u64::MAX - 1), None);
        assert_eq!(duration(2, 1, 1), None);
    }

    #[test]
    fn segment_clock_handles_scale_and_float_width_without_reading_clusters() {
        let duration = |value: &[u8], scale: &[u8]| {
            let mut info = vec![0x44, 0x89, 0x80 | value.len() as u8];
            info.extend_from_slice(value);
            info.extend_from_slice(scale);
            let mut data = vec![
                0x18,
                0x53,
                0x80,
                0x67,
                0xff,
                0x15,
                0x49,
                0xa9,
                0x66,
                0x80 | info.len() as u8,
            ];
            data.extend(info);
            header(&data).segment_duration(0..data.len() as u64)
        };
        let scale = [0x2a, 0xd7, 0xb1, 0x83, 0x1e, 0x84, 0x80];
        assert_eq!(duration(&321.5f32.to_be_bytes(), &[]), Some(322));
        assert_eq!(duration(&321.5f64.to_be_bytes(), &scale), Some(643));
        assert_eq!(duration(&f64::NAN.to_be_bytes(), &[]), None);
        assert_eq!(duration(&f32::INFINITY.to_be_bytes(), &scale), None);
        assert_eq!(duration(&[0; 3], &[]), None);
        assert_eq!(duration(&1f64.to_be_bytes(), &scale[..5]), None);
        assert_eq!(
            duration(&1f64.to_be_bytes(), &[scale, scale].concat()),
            None
        );
    }

    #[test]
    fn long_variable_rate_uses_media_clock_and_bounded_size_headers() {
        let rate = |version: u8, ticks: u64, sizes: Vec<u8>| {
            let mut mdhd = vec![0; if version == 0 { 12 } else { 20 }];
            mdhd[0] = version;
            mdhd.extend(1000u32.to_be_bytes());
            if version == 0 {
                mdhd.extend((ticks as u32).to_be_bytes());
            } else {
                mdhd.extend(ticks.to_be_bytes());
            }
            let mut runs = vec![0; 4];
            runs.extend(1025u32.to_be_bytes());
            for i in 0..1025 {
                runs.extend(1u32.to_be_bytes());
                runs.extend((if i % 2 == 0 { 30u32 } else { 50u32 }).to_be_bytes());
            }
            let table = [sizes, boxed(b"stts", &runs)].concat();
            let data = [
                boxed(b"mdhd", &mdhd),
                boxed(b"minf", &boxed(b"stbl", &table)),
            ]
            .concat();
            let mut reader = header(&data);
            reader.remaining = 20;
            let fps = reader.movie_rate(0..data.len() as u64);
            assert!(reader.remaining > 0);
            fps
        };
        let sizes = |name, width: u32, length: usize| {
            let mut body = vec![0; 4];
            body.extend(width.to_be_bytes());
            body.extend(1025u32.to_be_bytes());
            body.resize(12 + length, 1);
            boxed(name, &body)
        };
        let expected = Some(1_025_000.0 / 40_990.0);
        for size in [
            sizes(b"stsz", 64, 0),
            sizes(b"stsz", 0, 4100),
            sizes(b"stz2", 4, 513),
            sizes(b"stz2", 8, 1025),
            sizes(b"stz2", 16, 2050),
        ] {
            assert_eq!(rate(0, 40990, size.clone()), expected);
            assert_eq!(rate(1, 40990, size), expected);
        }
        for size in [
            sizes(b"stsz", 0, 4099),
            sizes(b"stz2", 4, 512),
            sizes(b"stz2", 3, 1025),
            [sizes(b"stsz", 64, 0), sizes(b"stz2", 8, 1025)].concat(),
        ] {
            assert_eq!(rate(0, 40990, size), None);
        }
        assert_eq!(rate(1, u64::MAX, sizes(b"stsz", 64, 0)), None);
        assert_eq!(rate(0, 0, sizes(b"stsz", 64, 0)), None);
    }

    #[test]
    fn rotated_movie_uses_track_matrix_and_weighted_sample_times() {
        let mut handler = [0; 12];
        handler[8..].copy_from_slice(b"vide");
        let mut timing = [0; 16];
        timing[12..].copy_from_slice(&1200u32.to_be_bytes());
        let times: Vec<u8> = [0u32, 2, 20, 20, 10, 40]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect();
        let media = boxed(
            b"mdia",
            &[
                boxed(b"hdlr", &handler),
                boxed(b"mdhd", &timing),
                boxed(b"minf", &boxed(b"stbl", &boxed(b"stts", &times))),
            ]
            .concat(),
        );
        for (version, offset) in [(0, 40), (1, 52)] {
            let mut track = vec![0; offset + 44];
            track[0] = version;
            for (at, value) in [(4, 1i32), (12, -1), (36, 1920), (40, 1080)] {
                track[offset + at..offset + at + 4].copy_from_slice(&(value << 16).to_be_bytes());
            }
            let video = boxed(b"trak", &[boxed(b"tkhd", &track), media.clone()].concat());
            let mut sound = [0; 12];
            sound[8..].copy_from_slice(b"soun");
            let audio = boxed(b"trak", &boxed(b"mdia", &boxed(b"hdlr", &sound)));
            let with_audio = boxed(b"moov", &[video.clone(), audio].concat());
            assert_eq!(
                header(&with_audio)
                    .movie(0..with_audio.len() as u64)
                    .unwrap()
                    .has_audio,
                Some(true)
            );
            let broken = boxed(b"moov", &[video.clone(), vec![0; 4]].concat());
            assert_eq!(
                header(&broken)
                    .movie(0..broken.len() as u64)
                    .unwrap()
                    .has_audio,
                None
            );
            let data = [boxed(b"mdat", b"ignored"), boxed(b"moov", &video)].concat();
            let end = data.len() as u64;
            let info = header(&data).movie(0..end).unwrap();
            assert_eq!(info.has_audio, Some(false));
            let multi = boxed(b"moov", &[video.as_slice(), video.as_slice()].concat());
            assert_eq!(
                header(&multi).movie(0..multi.len() as u64).unwrap().fps,
                None
            );
            assert_eq!(
                (info.width, info.height, info.fps),
                (1080., 1920., Some(45.))
            );
            assert!(header(&data).movie(0..end - 1).is_none());
        }
    }

    #[test]
    fn webm_uses_display_size_and_skips_audio_track() {
        fn ebml(id: &[u8], data: &[u8]) -> Vec<u8> {
            assert!(data.len() < 127);
            [id, &[0x80 | data.len() as u8], data].concat()
        }
        let video = ebml(
            &[0xe0],
            &[
                ebml(&[0xb0], &720u16.to_be_bytes()),
                ebml(&[0xba], &576u16.to_be_bytes()),
                ebml(&[0x54, 0xb0], &1024u16.to_be_bytes()),
            ]
            .concat(),
        );
        let track = ebml(
            &[0xae],
            &[
                video,
                ebml(&[0x83], &[1]),
                ebml(&[0x23, 0xe3, 0x83], &40_000_000u32.to_be_bytes()),
            ]
            .concat(),
        );
        let audio = ebml(&[0xae], &ebml(&[0x83], &[2]));
        let tracks = ebml(&[0x16, 0x54, 0xae, 0x6b], &[audio, track].concat());
        let data = [vec![0x18, 0x53, 0x80, 0x67, 0xff], tracks].concat();
        let end = data.len() as u64;
        let info = header(&data).matroska(0..end).unwrap();
        assert_eq!(info.has_audio, Some(true));
        assert_eq!(
            (info.width, info.height, info.fps),
            (1024., 576., Some(25.))
        );
        assert!(header(&data).matroska(0..end - 1).is_none());
        let mut limited = header(&data);
        limited.remaining = 2;
        assert!(limited.matroska(0..end).is_none());
    }
}
