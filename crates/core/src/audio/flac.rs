//! Streaming mono PCM16 encoder for sealed recorder drafts, RFC 9639 §§8–9.
//! One Rice partition per frame, fixed predictor or verbatim fallback.
use super::*;
use symphonia::{
    core::{audio::SampleBuffer, io::MediaSourceStream, probe::Hint},
    default::{get_codecs, get_probe},
};

const BLOCK: usize = 4096;

const CRC16: [u16; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u16) << 8;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc << 1) ^ if crc & 0x8000 != 0 { 0x8005 } else { 0 };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn header(out: &mut Vec<u8>, number: u32, count: usize) {
    // Fixed blocking, explicit block length, rate from STREAMINFO, mono, 16 bits.
    out.extend_from_slice(&[0xff, 0xf8, 0x70, 0x08]);
    // The recorder's 1 billion sample limit needs at most 4 coded bytes.
    if number < 128 {
        out.push(number as u8);
    } else {
        let extra = if number < 2048 {
            1
        } else if number < 65536 {
            2
        } else {
            3
        };
        out.push((0xffu8 << (7 - extra)) | ((number >> (6 * extra)) as u8));
        for n in (0..extra).rev() {
            out.push(0x80 | ((number >> (6 * n)) as u8 & 63));
        }
    }
    out.extend_from_slice(&((count - 1) as u16).to_be_bytes());
    let mut crc = 0u8;
    for &byte in out.iter() {
        crc ^= byte;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc & 128 != 0 { 7 } else { 0 };
        }
    }
    out.push(crc);
}

struct Bits<'a> {
    bytes: &'a mut Vec<u8>,
    pending: u32,
    count: u32,
}
impl Bits<'_> {
    fn put(&mut self, value: u32, width: u32) {
        self.pending = (self.pending << width) | value;
        self.count += width;
        while self.count >= 8 {
            self.count -= 8;
            self.bytes.push((self.pending >> self.count) as u8);
        }
    }

    fn rice(&mut self, value: u32, k: u32) {
        let mut zeros = value >> k;
        while zeros >= 16 {
            self.put(0, 16);
            zeros -= 16;
        }
        self.put(0, zeros);
        let flag = 1 << k;
        self.put(flag | (value & (flag - 1)), k + 1);
    }
}

fn frame(out: &mut Vec<u8>, index: u32, pcm: &[i16], residual: &mut Vec<u32>) {
    out.clear();
    header(out, index, pcm.len());
    let first = pcm[0];
    if pcm.iter().all(|&s| s == first) {
        out.push(0);
        out.extend_from_slice(&first.to_be_bytes());
    } else {
        // Predict from the preceding sample. Map signed differences to
        // nonnegative integers before choosing the Rice parameter.
        residual.clear();
        residual.extend(pcm.windows(2).map(|p| {
            let d = i32::from(p[1]) - i32::from(p[0]);
            ((d << 1) ^ (d >> 31)) as u32
        }));
        let mean = residual.iter().sum::<u32>() / residual.len() as u32;
        let k = mean.max(1).ilog2().min(14);
        let cost = 16 + 10 + residual.iter().map(|&v| (v >> k) + 1 + k).sum::<u32>();
        if cost >= pcm.len() as u32 * 16 {
            out.push(2);
            for s in pcm {
                out.extend_from_slice(&s.to_be_bytes());
            }
        } else {
            out.push(0x12);
            out.extend_from_slice(&first.to_be_bytes());
            let mut bits = Bits {
                bytes: out,
                pending: 0,
                count: 0,
            };
            bits.put(k, 10); // Rice method 0, partition order 0, 4-bit parameter.
            for &v in residual.iter() {
                bits.rice(v, k);
            }
            bits.put(0, (8 - bits.count) % 8);
        }
    }
    let crc = out.iter().fold(0u16, |crc, &byte| {
        (crc << 8) ^ CRC16[usize::from((crc >> 8) as u8 ^ byte)]
    });
    out.extend_from_slice(&crc.to_be_bytes());
}

pub(super) fn encode(
    source: &mut impl Read,
    out: &mut NamedTempFile,
    rate: u32,
    frames: u32,
) -> Result<blake3::Hash> {
    let mut info = [0u8; 42];
    info[..8].copy_from_slice(b"fLaC\x80\0\0\x22");
    let size = (BLOCK as u16).to_be_bytes();
    info[8..10].copy_from_slice(&size);
    info[10..12].copy_from_slice(&size);
    // Frame byte sizes and optional MD5 are unknown. Verify PCM separately.
    let format = (u64::from(rate) << 44) | (15 << 36) | u64::from(frames);
    info[18..26].copy_from_slice(&format.to_be_bytes());
    write_bytes(out, &info)?;
    let mut raw = vec![0; BLOCK * 2];
    let mut pcm = Vec::with_capacity(BLOCK);
    let mut encoded = Vec::with_capacity(BLOCK * 2 + 16);
    let mut residual = Vec::with_capacity(BLOCK);
    let mut hash = blake3::Hasher::new();
    for (index, start) in (0..frames as usize).step_by(BLOCK).enumerate() {
        let bytes = &mut raw[..(frames as usize - start).min(BLOCK) * 2];
        source.read_exact(bytes).map_err(err)?;
        hash.update(bytes);
        pcm.clear();
        pcm.extend(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes([b[0], b[1]])),
        );
        frame(&mut encoded, index as u32, &pcm, &mut residual);
        write_bytes(out, &encoded)?;
    }
    Ok(hash.finalize())
}

pub(super) fn verify(file: fs::File, rate: u32, frames: u32, expected: blake3::Hash) -> Result<()> {
    let mut hint = Hint::new();
    hint.with_extension("flac");
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut reader = get_probe()
        .format(&hint, stream, &Default::default(), &Default::default())
        .map_err(err)?
        .format;
    let params = &reader
        .default_track()
        .ok_or("Нет дорожки FLAC")?
        .codec_params;
    if params.sample_rate != Some(rate)
        || params.n_frames != Some(u64::from(frames))
        || params.bits_per_sample != Some(16)
    {
        return Err("Параметры FLAC не совпадают с записью".into());
    }
    let mut decoder = get_codecs()
        .make(params, &Default::default())
        .map_err(err)?;
    let mut count = 0u64;
    let mut hash = blake3::Hasher::new();
    let mut raw = Vec::with_capacity(BLOCK * 2);
    while count < u64::from(frames) {
        let packet = reader.next_packet().map_err(err)?;
        let decoded = decoder.decode(&packet).map_err(err)?;
        let spec = *decoded.spec();
        let n = decoded.frames();
        if spec.rate != rate
            || spec.channels.count() != 1
            || n == 0
            || n > BLOCK
            || packet.ts() != count
        {
            return Err("Повреждён кадр FLAC".into());
        }
        let mut samples = SampleBuffer::<i16>::new(n as u64, spec);
        samples.copy_interleaved_ref(decoded);
        raw.clear();
        raw.extend(samples.samples().iter().flat_map(|s| s.to_le_bytes()));
        hash.update(&raw);
        count += n as u64;
    }
    if count != u64::from(frames) || hash.finalize() != expected {
        return Err("Аудиоданные FLAC не совпадают с черновиком".into());
    }
    Ok(())
}
