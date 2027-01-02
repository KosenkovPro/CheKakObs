//! Standalone P0 replay. Never print buffer contents, paths or typed characters.
use super::{Desk, Entity, EntityInputHandler, Window, fs, scripted_key};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const INITIAL: &str = "---\nid: '007' # keep\n---\n# Большой заголовок\nТело 🧭\n";
const SHORT: &str = "---\nid: '007' # keep\n---\n# Б\nТело 🧭\n";
const NAME: &str = "A.md";
static DONE: AtomicBool = AtomicBool::new(false);

fn encoded(text: &str) -> String {
    format!("\u{feff}{}", text.replace('\n', "\r\n"))
}

#[cfg_attr(windows, test)]
#[cfg_attr(
    windows,
    ignore = "Requires CK_SECOND=1 and an isolated desktop profile"
)]
#[cfg_attr(
    not(windows),
    allow(
        dead_code,
        reason = "Unix runs this GPUI entry point from the separate native-ui main thread harness"
    )
)]
pub(crate) fn shorten_heading() {
    assert_eq!(std::env::var("CK_SECOND").as_deref(), Ok("1"));
    #[cfg(windows)]
    if std::env::var("CK_P0_HEADING_CHILD").as_deref() != Ok("1") {
        let profile = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "smoke::p0_heading::shorten_heading",
                "--ignored",
                "--nocapture",
            ])
            .env("LOCALAPPDATA", profile.path())
            .env("CK_P0_HEADING_CHILD", "1")
            .status()
            .unwrap();
        assert!(status.success());
        assert!(profile.path().join("CheKakObs").is_dir());
        return;
    }
    let profile = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
        .canonicalize()
        .unwrap();
    let temp = std::env::temp_dir().canonicalize().unwrap();
    assert!(profile.starts_with(&temp) && profile != temp);
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(std::env::temp_dir().join("CheKakObs-native-editor.lock"))
        .unwrap();
    lock.lock().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p0-heading-replay");
    fs::create_dir(&root).unwrap();
    fs::write(root.join(NAME), encoded(INITIAL)).unwrap();
    super::run(Some(root.clone()));
    verify_close(&root);
}

pub(super) fn verify_close(root: &Path) {
    assert!(DONE.load(Ordering::SeqCst));
    assert!(fs::read(root.join(NAME)).unwrap() == encoded(SHORT).as_bytes());
}

pub(super) fn requested(dir: &Path) -> bool {
    dir.ends_with("p0-heading-replay")
}

pub(super) fn exercise(desk: Entity<Desk>, dir: PathBuf, w: &mut Window) {
    step(desk, dir, 0, 0, w);
}

fn step(desk: Entity<Desk>, dir: PathBuf, phase: usize, wait: usize, w: &mut Window) {
    w.on_next_frame(move |w, cx| {
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        if phase == 1 {
            let ready = {
                let s = desk.read(cx);
                s.tabs
                    .get(s.active)
                    .is_some_and(|t| !t.opening && t.n.path == NAME)
            };
            if !ready {
                assert!(wait < 300, "S01 open timeout");
                step(desk, dir, phase, wait + 1, w);
                w.refresh();
                return;
            }
            desk.update(cx, |s, cx| s.focus_document(w, cx));
        }
        if phase == 0 {
            desk.update(cx, |s, cx| {
                s.edit_note(NAME.into(), w, cx);
                s.focus_document(w, cx);
            });
        } else {
            if phase == 3 || phase == 4 {
                let key = match (cfg!(target_os = "macos"), phase) {
                    (true, 3) => "cmd-z",
                    (true, _) => "cmd-shift-z",
                    (false, 3) => "ctrl-z",
                    (false, _) => "ctrl-y",
                };
                scripted_key(key, w, cx);
            }
            desk.update(cx, |s, cx| {
                let expected = if phase == 1 || phase == 3 {
                    INITIAL
                } else {
                    SHORT
                };
                let editor = s.tabs[s.active].e.clone();
                assert!(editor.read(cx).value().as_ref() == expected);
                assert!(s.sync(w, cx));
                let note = s.v.read(NAME).unwrap();
                assert!(note.text == expected && note.rev == s.tabs[s.active].n.rev);
                assert!(fs::read(dir.join(NAME)).unwrap() == encoded(expected).as_bytes());
                let action = ["open", "before", "shorten", "undo", "redo"][phase];
                eprintln!("P0 S01 {action} revision={}", note.rev);
                if phase == 1 {
                    let start = INITIAL.find("ольшой").unwrap();
                    let end = INITIAL.find("\nТело").unwrap();
                    editor.update(cx, |e, cx| {
                        e.set_selected_range(start..end, cx);
                        e.replace_text_in_range(None, "", w, cx);
                    });
                }
            });
        }
        if phase == 4 {
            DONE.store(true, Ordering::SeqCst);
            w.remove_window();
        } else {
            step(desk, dir, phase + 1, 0, w);
            w.refresh();
        }
    });
}
