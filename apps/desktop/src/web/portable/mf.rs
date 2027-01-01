//! One silent Windows thumbnail. The worker receives only an inherited
//! read handle and integer timestamps. A missing codec falls back to FFmpeg.
use super::*;
use std::io::Write;
use std::process::ExitCode;

const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;

unsafe extern "C" {
    fn ck_movie_frame(start: i64, end: i64, pixels: *mut u8, size: *mut u32) -> i32;
}

fn bounds(width: u32, height: u32) -> Option<usize> {
    ((1..=WIDTH).contains(&width) && (1..=HEIGHT).contains(&height))
        .then(|| (width * height * 4) as usize)
}

fn ticks(start: u64, end: u64) -> Option<(i64, i64)> {
    if end != 0 && end <= start {
        return None;
    }
    let to_ticks = |ms: u64| i64::try_from(ms.checked_mul(10_000)?).ok();
    Some((to_ticks(start)?, to_ticks(end)?))
}

pub(crate) fn mf_thumbnail() -> ExitCode {
    let parse = |arg: std::ffi::OsString| arg.to_str()?.parse::<u64>().ok();
    let mut args = std::env::args_os().skip(2);
    let Some((start, end)) = args
        .next()
        .and_then(parse)
        .zip(args.next().and_then(parse))
        .filter(|_| args.next().is_none())
        .and_then(|(a, b)| ticks(a, b))
    else {
        return ExitCode::FAILURE;
    };
    let mut pixels = vec![0u8; (WIDTH * HEIGHT * 4) as usize];
    let mut size = [0u32; 2];
    // SAFETY: the synchronous worker writes at most 640 x 360 BGRA pixels
    // and two dimensions, keeping no pointers after it returns.
    let ok = unsafe { ck_movie_frame(start, end, pixels.as_mut_ptr(), size.as_mut_ptr()) };
    let Some(length) = bounds(size[0], size[1]).filter(|_| ok == 1) else {
        return ExitCode::FAILURE;
    };
    let mut pipe = std::io::stdout().lock();
    if pipe
        .write_all(&size[0].to_le_bytes())
        .and_then(|_| pipe.write_all(&size[1].to_le_bytes()))
        .and_then(|_| pipe.write_all(&pixels[..length]))
        .and_then(|_| pipe.flush())
        .is_ok()
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn receive(mut pipe: impl Read) -> Option<(u32, u32, Vec<u8>)> {
    let mut header = [0u8; 8];
    pipe.read_exact(&mut header).ok()?;
    let width = u32::from_le_bytes(header[..4].try_into().ok()?);
    let height = u32::from_le_bytes(header[4..].try_into().ok()?);
    let mut bytes = vec![0; bounds(width, height)?];
    pipe.read_exact(&mut bytes).ok()?;
    Some((width, height, bytes))
}

pub(super) fn read(req: &Request) -> Option<Update> {
    let (_, expected) = req.thumbnail.as_ref()?;
    let (source, _) = req.vault.open_video_track(&req.path).ok()?;
    if profile::stamp(&source) != Some(*expected) || req.output.is_closed() {
        return None;
    }
    #[cfg(test)]
    let exe = crate::test_worker_executable().ok()?;
    #[cfg(not(test))]
    let exe = std::env::current_exe().ok()?;
    let mut cmd = decoder_process(exe);
    cmd.arg("--mf-thumbnail")
        .arg(req.start.to_string())
        .arg(req.end.unwrap_or_default().to_string());
    let (_child, stdout) = pipe(&mut cmd, source, "Media Foundation").ok()?;
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("mf-thumbnail".into())
        .spawn(move || {
            if let Some(frame) = receive(stdout) {
                let _ = tx.send(frame);
            }
        })
        .ok()?;
    let started = Instant::now();
    while !req.output.is_closed() && started.elapsed() < Duration::from_secs(3) {
        match rx.recv_timeout(Duration::from_millis(16)) {
            Ok((width, height, bytes)) => {
                return Some(Update {
                    format: profile::Output {
                        width,
                        height,
                        ..profile::Output::fallback()
                    },
                    at: req.start,
                    bytes,
                    audio: AudioStatus::Unavailable,
                });
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_thumbnail_rejects_bad_ranges_and_incomplete_frames() {
        assert_eq!(ticks(1234, 0), Some((12_340_000, 0)));
        assert_eq!(ticks(100, 100), None);
        assert_eq!(ticks(0, u64::MAX), None);
        assert_eq!(bounds(u32::MAX, 360), None);
        assert_eq!(bounds(640, 361), None);
        let mut data = vec![1, 0, 0, 0, 1, 0, 0, 0, 3, 2, 1];
        assert!(receive(&data[..]).is_none());
        data.push(255);
        assert_eq!(receive(&data[..]), Some((1, 1, vec![3, 2, 1, 255])));
    }
}
