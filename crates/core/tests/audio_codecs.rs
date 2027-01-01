use std::{fs, process::Command};
use vault::{LocalMedia, Vault};
#[test]
#[ignore = "uses the local FFmpeg CLI to synthesize test input"]
fn local_codecs() {
    let dir = tempfile::tempdir().unwrap();
    let mut failures = Vec::new();
    for (ext, codec) in [
        ("wav", "pcm_s24le"),
        ("wav", "pcm_f32le"),
        ("mp3", "libmp3lame"),
        ("m4a", "aac"),
        ("m4a", "alac"),
        ("flac", "flac"),
        ("ogg", "libvorbis"),
        ("ogg", "libopus"),
        ("opus", "libopus"),
        ("webm", "libopus"),
        ("webm", "libvorbis"),
        ("3gp", "aac"),
    ] {
        let path = format!("Звук {codec}.{ext}");
        let file = dir.path().join(&path);
        let out = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "aevalsrc=0.25*sin(2*PI*440*t)|0.1*sin(2*PI*660*t):s=44100:d=3",
                "-c:a",
                codec,
            ])
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let bytes = fs::read(&file).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        assert_eq!(v.local_media(&path), Some(LocalMedia::Audio));
        assert_eq!(
            v.audio_target("Test.md", &path.replace(' ', "%20"))
                .unwrap()
                .unwrap(),
            path
        );
        let test = || -> Result<(), String> {
            let mut sound = v.playback(&path)?;
            eprintln!("{path} · {} Hz · {} frames", sound.rate, sound.frames);
            let rate = if codec == "libopus" { 48_000 } else { 44_100 };
            if sound.rate != rate || sound.frames.abs_diff(3 * rate) > 4096 {
                return Err("timing".into());
            }
            let mut count = 0;
            let mut max = [0f32; 2];
            while let Some(sample) = sound.next_stereo()? {
                for i in 0..2 {
                    max[i] = max[i].max(sample[i].abs())
                }
                count += 1;
                if count > 3 * rate + 7700 {
                    return Err("too long".into());
                }
            }
            if count < 3 * rate - 5300 || max[0] < 0.16 || max[1] < 0.06 || max[0] <= max[1] {
                return Err(format!("samples {count} {max:?}"));
            }
            let mut seek = v.playback_at(&path, Some(&sound.version), 2 * rate)?;
            let mut n = 0u32;
            while seek.next_stereo()?.is_some() {
                n += 1;
            }
            if n.abs_diff(rate) > 4096 {
                return Err(format!("seek produced {n}"));
            }
            seek.seek_frame(0)?;
            if seek.next_stereo()?.is_none() {
                return Err("rewind".into());
            }
            Ok(())
        };
        if let Err(e) = test() {
            failures.push((path, e))
        }
        assert_eq!(fs::read(file).unwrap(), bytes);
    }
    assert!(failures.is_empty(), "{failures:?}")
}
