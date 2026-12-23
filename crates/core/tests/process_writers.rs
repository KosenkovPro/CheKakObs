use std::{
    env, fs,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use vault::Vault;

const NAME: &str = "Редакторы.md";
const ROLE: &str = "CK_TEST_WRITER_ROLE";
fn text(label: &str) -> String {
    format!("---\ntags: [общая]\n---\n{label}\n")
}
fn raw(label: &str) -> String {
    format!("\u{feff}{}", text(label).replace('\n', "\r\n"))
}

fn wait(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "Timeout waiting for {path:?}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn child(root: &Path, role: &str) {
    let dir = root.join("vault");
    let mut v = Vault::open(&dir).unwrap();
    let file = dir.join(NAME);
    let note = v.read(NAME).unwrap();
    if role == "recover" {
        let (won, lost) = if note.text == text("А") {
            ("А", "Б")
        } else {
            ("Б", "А")
        };
        let drafts = v.drafts().unwrap();
        assert_eq!(drafts.len(), 1);
        assert_eq!(v.snapshot_text(NAME, &drafts[0]).unwrap(), text(lost));
        let copy = v.recover_draft(&drafts[0]).unwrap();
        assert_ne!(copy, NAME);
        assert_eq!(fs::read(dir.join(copy)).unwrap(), raw(lost).as_bytes());
        assert_eq!(fs::read(file).unwrap(), raw(won).as_bytes());
        return;
    }
    assert!(matches!(role, "А" | "Б"));
    assert_eq!(note.text, text("Основа"));
    let local = text(role);
    let mut draft = None;
    v.preserve_buffer(&note, &local, &mut draft).unwrap();
    fs::write(root.join(role), []).unwrap();
    wait(&root.join("start"));
    match v.save(NAME, &note.rev, &local) {
        Ok(_) => {
            draft.unwrap().clear().unwrap();
            fs::write(root.join("committed"), []).unwrap();
        }
        Err(err) => {
            assert!(
                err.contains("другом окне") || err.contains("Конфликт"),
                "{err}"
            );
            wait(&root.join("committed"));
            assert!(
                v.save(NAME, &note.rev, &local)
                    .unwrap_err()
                    .contains("Конфликт")
            );
        }
    }
}

#[test]
fn separate_processes_recover_losing_edit() {
    if let Ok(role) = env::var(ROLE) {
        let dir = env::current_dir().unwrap();
        child(&dir, &role);
        return;
    }
    for shared in [true, false] {
        run_race(shared);
    }
}

fn run_race(shared: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("vault");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join(NAME), raw("Основа")).unwrap();
    let spawn = |role: &str, profile: &str| {
        Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "separate_processes_recover_losing_edit",
                "--nocapture",
            ])
            .env(
                "LOCALAPPDATA",
                root.join(if shared { "profile" } else { profile }),
            )
            .env(ROLE, role)
            .current_dir(root)
            .spawn()
            .unwrap()
    };
    let mut writers = [spawn("А", "profile-a"), spawn("Б", "profile-b")];
    // Neither process can save until both read the same revision and checkpointed.
    for name in ["А", "Б"] {
        wait(&root.join(name));
    }
    fs::write(root.join("start"), []).unwrap();
    let results = writers.each_mut().map(|p| p.wait().unwrap());
    assert!(results.iter().all(|s| s.success()), "{results:?}");
    let winner = fs::read(dir.join(NAME)).unwrap();
    let losing_profile = if winner == raw("А").as_bytes() {
        "profile-b"
    } else {
        assert_eq!(winner, raw("Б").as_bytes());
        "profile-a"
    };
    assert!(spawn("recover", losing_profile).wait().unwrap().success());
}
