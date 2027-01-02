//! Run only on a disposable volume prepared by scripts/check-quota.{ps1,sh}.
#![cfg(any(windows, target_os = "linux", target_os = "macos"))]
use std::{env, fs, io::Write, path::Path};
use vault::Vault;

fn full(error: &str) {
    #[cfg(windows)]
    let codes = [39, 112, 1295, 1816];
    #[cfg(unix)]
    let codes = [rustix::io::Errno::NOSPC, rustix::io::Errno::DQUOT].map(|e| e.raw_os_error());
    assert!(
        codes
            .iter()
            .any(|code| error.contains(&format!("os error {code})"))),
        "{error}"
    );
}

#[test]
#[ignore = "Requires the private volume and profile from scripts/check-quota.{ps1,sh}"]
fn storage_pressure() {
    let id = env::var("CK_PRESSURE_ID").unwrap();
    assert!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    let root = env::var("CK_PRESSURE_VOLUME").unwrap();
    #[cfg(windows)]
    assert!(
        regex::Regex::new(r"^\\\\\?\\Volume\{[0-9a-fA-F-]{36}\}\\$")
            .unwrap()
            .is_match(&root)
    );
    let volume = Path::new(&root);
    assert_eq!(fs::read_to_string(volume.join("test-id")).unwrap(), id);
    let home = env::var_os("LOCALAPPDATA").unwrap();
    let profile = Path::new(&home).starts_with(volume);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let sandbox = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/checks")
            .join(&id)
            .canonicalize()
            .unwrap();
        assert_eq!(volume, sandbox.join("volume"));
        assert_eq!(volume.canonicalize().unwrap(), volume);
        assert_ne!(
            volume.metadata().unwrap().dev(),
            sandbox.metadata().unwrap().dev()
        );
        let stats = rustix::fs::statvfs(volume).unwrap();
        let size = u128::from(stats.f_blocks) * u128::from(stats.f_frsize);
        assert!((16 * 1024 * 1024..=96 * 1024 * 1024).contains(&size));
        let base = if profile { volume } else { &sandbox };
        assert_eq!(Path::new(&home), base.join("profile"));
        assert_eq!(Path::new(&home).canonicalize().unwrap(), Path::new(&home));
    }
    let dir = if profile {
        tempfile::tempdir_in(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/checks")
                .join(&id),
        )
    } else {
        tempfile::tempdir_in(volume)
    }
    .unwrap();
    let path = "Тест.md";
    let file = dir.path().join(path);
    let original = format!(
        "\u{feff}---\r\ncustom: \"007\" # сохранить\r\n---\r\n{}\r\n",
        "До".repeat(262144)
    );
    fs::write(&file, &original).unwrap();
    let edited = format!("{}\n", "Правка 🧭".repeat(131072));
    let v = Vault::open(dir.path()).unwrap();
    let note = v.read(path).unwrap();
    let mut slot = None;
    let draft = note.encoded(&edited).unwrap();
    v.checkpoint(path, &draft, &mut slot).unwrap();
    assert_eq!(v.history(path).unwrap().len(), 1);
    let mut fill = tempfile::NamedTempFile::new_in(volume).unwrap();
    let chunk = vec![0x59; 256 * 1024];
    let mut allocated = 0;
    for _ in 0..=512 {
        match fill.write_all(&chunk) {
            Ok(()) => allocated += chunk.len(),
            Err(e) => {
                full(&e.to_string());
                break;
            }
        }
    }
    assert!(allocated <= 128 * 1024 * 1024, "unexpected volume capacity");
    eprintln!("Volume pressure profile={profile} fill_bytes={allocated}");
    if profile {
        let error = v
            .checkpoint(path, &note.encoded(&edited.repeat(2)).unwrap(), &mut slot)
            .unwrap_err();
        full(&error);
        assert!(error.contains("черновик в профиле"));
        eprintln!("Checkpoint refused {error}");
    }
    let error = v.save(path, &note.rev, &edited).unwrap_err();
    full(&error);
    assert!(error.contains(if profile {
        "историю в профиле"
    } else {
        "заметку в хранилище"
    }));
    eprintln!("Save refused {error}");
    assert_eq!(fs::read(&file).unwrap(), original.as_bytes());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    drop(v);
    let v = Vault::open(dir.path()).unwrap();
    let entries = v.history(path).unwrap();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].draft);
    let recovered = v.snapshot_text(path, &entries[0]).unwrap();
    assert_eq!(recovered, edited);
    fill.close().unwrap();
    let rev = v.save(path, &note.rev, &recovered).unwrap();
    assert_eq!(v.read(path).unwrap().rev, rev);
    assert_eq!(fs::read(&file).unwrap(), draft.as_bytes());
    let history = v.history(path).unwrap();
    let prior = history.iter().find(|h| !h.draft).unwrap();
    assert_eq!(v.snapshot_text(path, prior).unwrap(), note.text);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    slot.take().unwrap().clear().unwrap();
    eprintln!("Recovered draft after reopen and retained original history profile={profile}");
}
