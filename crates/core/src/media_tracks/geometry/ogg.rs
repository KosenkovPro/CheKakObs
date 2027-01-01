//! RFC 3533 beginning-of-stream pages and Theora identification header.
//! The decoder validates the bitstream. These hints never enable a new input.
use super::{Headers, Read, Seek, VideoGeometry};

impl<R: Read + Seek> Headers<R> {
    // Theora 6.2 and Appendix A. Read page headers and the identification
    // packet only. Never search for a capture pattern inside compressed data.
    pub(super) fn ogg_duration(&mut self, end: u64) -> Option<u64> {
        let mut offset = 0;
        let mut stream = None;
        let mut seq = 0u32;
        let mut started = false;
        let mut duration: Option<u64> = None;
        let mut previous = 0;
        // Only concatenate video-only links with identical identification
        // packets. A multiplexed link can have a longer audio timeline.
        let mut total = 0u64;
        let mut serials = std::collections::BTreeSet::new();
        let mut identification = None;
        let mut multiplexed = false;
        let mut lacing = [0; 255];
        while offset < end {
            let page = self.field::<27>(&(offset..end), 0)?;
            if &page[..5] != b"OggS\0" || page[5] & !7 != 0 {
                return None;
            }
            let n = usize::from(page[26]);
            self.input.read_exact(&mut lacing[..n]).ok()?;
            let len = lacing[..n].iter().map(|&v| u64::from(v)).sum::<u64>();
            offset = offset.checked_add(27 + n as u64 + len)?;
            if offset > end {
                return None;
            }
            let id = u32::from_le_bytes(page[14..18].try_into().ok()?);
            let number = u32::from_le_bytes(page[18..22].try_into().ok()?);
            if page[5] & 2 != 0 {
                if page[5] != 2 || number != 0 || n == 0 || !serials.insert(id) {
                    return None;
                }
                if started {
                    if multiplexed {
                        return None;
                    }
                    total = total.checked_add(duration.take()?)?;
                    started = false;
                    stream = None;
                    seq = 0;
                    previous = 0;
                } else if serials.len() > 1 {
                    multiplexed = true;
                    if total != 0 {
                        return None;
                    }
                }
                if lacing[0] >= 42 {
                    let mut packet = [0; 42];
                    self.input.read_exact(&mut packet).ok()?;
                    if packet.starts_with(b"\x80theora") {
                        if stream.is_some() || packet[8] != 2 {
                            return None;
                        }
                        theora(&packet)?.fps?;
                        if identification
                            .replace(packet)
                            .is_some_and(|prev| prev != packet)
                        {
                            return None;
                        }
                        let shift = (u16::from_be_bytes([packet[40], packet[41]]) >> 5) & 31;
                        let num = u32::from_be_bytes(packet[22..26].try_into().ok()?);
                        let den = u32::from_be_bytes(packet[26..30].try_into().ok()?);
                        stream = Some((id, shift, num, den, packet[9] == 0));
                    }
                }
                continue;
            }
            started = true;
            let (video, shift, num, den, legacy) = stream?;
            if id != video {
                if !serials.contains(&id) {
                    return None;
                }
                continue;
            }
            seq = seq.checked_add(1)?;
            if number != seq || duration.is_some() {
                return None;
            }
            let pos = u64::from_le_bytes(page[6..14].try_into().ok()?);
            if pos == u64::MAX && page[5] & 4 == 0 {
                continue;
            }
            if pos > i64::MAX as u64 {
                return None;
            }
            let frames = (pos >> shift) + (pos & ((1u64 << shift) - 1));
            if frames < previous {
                return None;
            }
            previous = frames;
            if page[5] & 4 != 0 {
                if n == 0 || lacing[n - 1] == 255 || frames == 0 {
                    return None;
                }
                // Version 3.2.0 indexes the last frame instead of counting it.
                let count = u128::from(frames) + u128::from(legacy);
                let scale = u128::from(num);
                let ms = (count * u128::from(den) * 1000 + scale / 2) / scale;
                duration = Some(u64::try_from(ms).ok()?).filter(|&v| v > 0);
            }
        }
        total
            .checked_add(duration?)
            .filter(|&ms| ms <= i64::MAX as u64)
    }

    pub(super) fn ogg(&mut self, end: u64) -> Option<VideoGeometry> {
        let mut offset = 0;
        let mut audio = Some(false);
        let mut layout: Option<VideoGeometry> = None;
        // A multiplexed presentation places all BOS pages before ordinary
        // pages. Never search the payload or follow a second chained movie.
        for _ in 0..64 {
            let page = self.field::<27>(&(offset..end), 0)?;
            if &page[..5] != b"OggS\0" || page[5] & !7 != 0 {
                return None;
            }
            if page[5] & 2 == 0 {
                let mut layout = layout?;
                layout.has_audio = audio;
                return Some(layout);
            }
            if page[5] & 1 != 0 || page[18..22] != [0; 4] || page[26] == 0 {
                return None;
            }
            let n = usize::from(page[26]);
            let mut lacing = [0; 255];
            self.input.read_exact(&mut lacing[..n]).ok()?;
            let start = offset.checked_add(27 + n as u64)?;
            offset = start.checked_add(lacing[..n].iter().map(|&v| u64::from(v)).sum())?;
            if offset > end {
                return None;
            }
            // Only inspect the prefix of the first packet of each stream.
            let mut prefix = [0; 42];
            let size = usize::from(lacing[0]).min(prefix.len());
            self.input.read_exact(&mut prefix[..size]).ok()?;
            let packet = &prefix[..size];
            if packet.starts_with(b"\x80theora") {
                if layout.is_none() {
                    layout = Some(theora(packet)?);
                }
            } else if [
                b"\x01vorbis".as_slice(),
                b"OpusHead",
                b"\x7fFLAC",
                b"Speex   ",
            ]
            .iter()
            .any(|id| packet.starts_with(id))
            {
                audio = Some(true);
            } else if !packet.starts_with(b"fishead\0") && audio != Some(true) {
                audio = None;
            }
        }
        None
    }
}

fn theora(packet: &[u8]) -> Option<VideoGeometry> {
    if packet.len() < 42 || packet[7] != 3 {
        return None;
    }
    let short = |i: usize| u32::from(u16::from_be_bytes([packet[i], packet[i + 1]]));
    let triple = |i: usize| u32::from_be_bytes([0, packet[i], packet[i + 1], packet[i + 2]]);
    let word =
        |i: usize| u32::from_be_bytes([packet[i], packet[i + 1], packet[i + 2], packet[i + 3]]);
    let (width, height) = (triple(14), triple(17));
    if width + u32::from(packet[20]) > short(10) * 16
        || height + u32::from(packet[21]) > short(12) * 16
    {
        return None;
    }
    let (num, den) = (word(22), word(26));
    if num == 0 || den == 0 {
        return None;
    }
    let (x, y) = (triple(30), triple(33));
    let aspect = if x == 0 || y == 0 {
        1.
    } else {
        f64::from(x) / f64::from(y)
    };
    VideoGeometry::new(
        f64::from(width) * aspect,
        f64::from(height),
        Some(f64::from(num) / f64::from(den)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn page(id: u32, bos: bool, packet: &[u8]) -> Vec<u8> {
        let mut data = vec![0; 28];
        data[..4].copy_from_slice(b"OggS");
        data[5] = if bos { 2 } else { 0 };
        data[14..18].copy_from_slice(&id.to_le_bytes());
        data[18] = u8::from(!bos);
        data[26] = 1;
        data[27] = packet.len() as u8;
        data.extend_from_slice(packet);
        data
    }

    fn parse(data: &[u8]) -> Option<VideoGeometry> {
        Headers {
            input: Cursor::new(data),
            remaining: 4096,
        }
        .ogg(data.len() as u64)
    }

    #[test]
    fn bounded_theora_duration_tracks_video_serial_and_revision() {
        let mut info = [0; 42];
        info[..10].copy_from_slice(b"\x80theora\x03\x02\x01");
        info[10..20].copy_from_slice(&[0, 45, 0, 36, 0, 2, 208, 0, 2, 64]);
        info[22..26].copy_from_slice(&25u32.to_be_bytes());
        info[26..30].copy_from_slice(&1u32.to_be_bytes());
        info[40..42].copy_from_slice(&(6u16 << 5).to_be_bytes());
        let mut eos = page(1, false, b"x");
        eos[5] = 4;
        eos[6..14].copy_from_slice(&((40u64 << 6) + 10).to_le_bytes());
        let read = |data: &[u8]| {
            Headers {
                input: Cursor::new(data),
                remaining: 512,
            }
            .ogg_duration(data.len() as u64)
        };
        let audio = page(2, true, b"OpusHead");
        let bytes = [
            audio,
            page(1, true, &info),
            eos.clone(),
            page(2, false, b"OggS"),
        ]
        .concat();
        assert_eq!(read(&bytes), Some(2000));
        assert_eq!(read(&bytes[..bytes.len() - 1]), None);
        let mut second_end = eos.clone();
        second_end[14..18].copy_from_slice(&3u32.to_le_bytes());
        let first = [page(1, true, &info), eos.clone()].concat();
        let next = [page(3, true, &info), second_end.clone()].concat();
        assert_eq!(read(&[first.clone(), next.clone()].concat()), Some(4000));
        assert_eq!(read(&[first.clone(), first.clone()].concat()), None);
        assert_eq!(read(&[bytes, next].concat()), None);
        info[9] = 0;
        assert_eq!(
            read(&[first, page(3, true, &info), second_end].concat()),
            None
        );
        assert_eq!(
            read(&[page(1, true, &info), eos.clone()].concat()),
            Some(2040)
        );
        eos[18] = 3;
        assert_eq!(read(&[page(1, true, &info), eos].concat()), None);
    }

    #[test]
    fn theora_multiplex_uses_picture_crop_aspect_and_all_start_pages() {
        let mut info = [0; 42];
        info[..10].copy_from_slice(b"\x80theora\x03\x02\x01");
        info[10..20].copy_from_slice(&[0, 45, 0, 36, 0, 2, 208, 0, 2, 64]);
        info[22..26].copy_from_slice(&30000u32.to_be_bytes());
        info[26..30].copy_from_slice(&1001u32.to_be_bytes());
        info[30..36].copy_from_slice(&[0, 0, 16, 0, 0, 15]);
        let video = page(1, true, &info);
        let next = page(1, false, b"header");
        let audio = page(2, true, b"\x01vorbis");
        let hint = parse(&[video.clone(), next.clone()].concat()).unwrap();
        assert_eq!(
            (hint.width, hint.height, hint.has_audio),
            (768., 576., Some(false))
        );
        assert_eq!(hint.fps, Some(30000. / 1001.));
        for pages in [
            [video.clone(), audio.clone(), next.clone()],
            [audio, video.clone(), next.clone()],
        ] {
            assert_eq!(parse(&pages.concat()).unwrap().has_audio, Some(true));
        }
        let unknown = page(2, true, b"unknown");
        assert_eq!(
            parse(&[video.clone(), unknown, next.clone()].concat())
                .unwrap()
                .has_audio,
            None
        );
        assert!(parse(&video).is_none());
        info[20] = 1;
        assert!(parse(&[page(1, true, &info), next].concat()).is_none());
    }
}
