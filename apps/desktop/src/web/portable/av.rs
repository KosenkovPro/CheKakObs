//! The same executable handles bounded, numeric movie requests. Neither
//! filenames nor URI strings cross the process boundary.
use super::{Command, Stream};
use std::process::ExitCode;

unsafe extern "C" {
    fn ck_read_movie(
        mode: i32,
        kind: i32,
        from: i64,
        to: i64,
        speed: i32,
        width: i32,
        height: i32,
        rate: i32,
    ) -> i32;
}

pub(crate) fn av_reader() -> ExitCode {
    let values = std::env::args_os()
        .skip(2)
        .map(|s| s.to_str()?.parse::<i64>().ok())
        .collect::<Option<Vec<_>>>();
    let Some(&[mode, kind, start, end, speed, width, height, rate]) = values.as_deref() else {
        return ExitCode::FAILURE;
    };
    let valid = match mode {
        0 => start == 0 && end == 0 && width == 0 && height == 0 && rate == 0,
        1 => {
            (2..=1920).contains(&width)
                && (2..=1920).contains(&height)
                && width * height <= 2_100_000
                && (1000..=60000).contains(&rate)
        }
        2 => width == 0 && height == 0 && (8000..=384000).contains(&rate),
        _ => false,
    };
    if !valid
        || !(0..=2).contains(&kind)
        || !(50..=200).contains(&speed)
        || start < 0
        || (end != 0 && end <= start)
        || end.max(start) > i64::MAX / 1000
    {
        return ExitCode::FAILURE;
    }
    // SAFETY: all integer ranges above fit the Objective-C entry point.
    let result = unsafe {
        ck_read_movie(
            mode as i32,
            kind as i32,
            start,
            end,
            speed as i32,
            width as i32,
            height as i32,
            rate as i32,
        )
    };
    if result == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn command(mime: &str, mode: u32) -> vault::Result<Command> {
    let kind = match mime {
        "video/mp4" => "0",
        "video/quicktime" => "1",
        "video/3gpp" => "2",
        _ => return Err("Нет системного декодера для контейнера".into()),
    };
    #[cfg(test)]
    let path = crate::test_worker_executable();
    #[cfg(not(test))]
    let path = std::env::current_exe();
    let mut cmd = Command::new(path.map_err(|e| e.to_string())?);
    cmd.arg("--av-reader").arg(mode.to_string()).arg(kind);
    Ok(cmd)
}

pub(super) fn probe_command(mime: &str) -> vault::Result<Command> {
    let mut cmd = command(mime, 0)?;
    cmd.args(["0", "0", "100", "0", "0", "0"]);
    Ok(cmd)
}

pub(super) fn decoder_command(
    mime: &str,
    start: u64,
    end: Option<u64>,
    stream: &Stream,
    speed: u32,
) -> vault::Result<Option<Command>> {
    let (mode, w, h, rate) = match stream {
        Stream::Video(f, _) if f.native => (1, f.width, f.height, f.milli_fps),
        Stream::Audio(rate, true) => (2, 0, 0, u64::from(*rate)),
        _ => return Ok(None),
    };
    let mut cmd = command(mime, mode)?;
    cmd.args([
        start.to_string(),
        end.unwrap_or_default().to_string(),
        speed.to_string(),
        w.to_string(),
        h.to_string(),
        rate.to_string(),
    ]);
    Ok(Some(cmd))
}
