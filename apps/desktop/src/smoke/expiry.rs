use super::*;
use std::time::{Duration, SystemTime};

pub(super) fn prepare(dir: &std::path::Path) {
    let profile = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
    assert_eq!(profile.parent(), Some(std::env::temp_dir().as_path()));
    assert_eq!(fs::read_dir(&profile).unwrap().count(), 0);
    let v = vault::Vault::open(dir).unwrap();
    let mut rev = v.read("A.md").unwrap().rev;
    for text in ["Первая", "Вторая", "Третья", BASE] {
        rev = v.save("A.md", &rev, text).unwrap();
    }
    let history = profile.join("CheKakObs/history");
    let mut dirs = fs::read_dir(history).unwrap();
    let versions = dirs.next().unwrap().unwrap().path();
    assert!(dirs.next().is_none());
    let mut count = 0;
    for item in fs::read_dir(&versions).unwrap() {
        let file = item.unwrap().path();
        if file.extension().is_some_and(|e| e == "md") {
            assert!(file.symlink_metadata().unwrap().is_file());
            fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(SystemTime::now() - Duration::from_secs((14 + count) * 86400))
                .unwrap();
            if count == 0 {
                let stage = versions.join(".ck-expire-AbC123");
                fs::create_dir(&stage).unwrap();
                fs::rename(&file, stage.join(file.file_name().unwrap())).unwrap();
            }
            count += 1;
        }
    }
    assert_eq!(count, 4);
    v.checkpoint("A.md", "Сохранить черновик", &mut None)
        .unwrap();
}

pub(super) fn start(desk: Entity<Desk>, w: &mut Window) {
    w.on_next_frame(move |w, cx| {
        desk.update(cx, |s, cx| {
            s.open("A.md".into(), w, cx);
            assert_eq!(s.workspace.retention, vault::Retention::Unlimited);
            s.action(Cmd::History, w, cx);
        });
        step(desk, w, 0, 0, false)
    })
}
fn step(desk: Entity<Desk>, w: &mut Window, n: usize, wait: usize, ready: bool) {
    let ids = [
        19997, 19993, 19994, 20000, 156101, 19995, 19994, 19996, 19990,
    ];
    if !ready {
        MERGE_POINT.with(|p| p.set((ids[n], None)))
    }
    w.refresh();
    w.on_next_frame(move |w, cx| {
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        let s = desk.read(cx);
        let loaded = s.sidebar.history_request.is_none()
            && s.move_progress.is_none()
            && (n != 4
                || s.review
                    .as_ref()
                    .is_some_and(|r| r.history_text().is_some()));
        if !ready || !loaded || MERGE_POINT.with(|p| p.get().1.is_none()) {
            assert!(wait < 300, "expiry step {n}, status {}", s.status);
            MERGE_POINT.with(|p| p.set((ids[n], None)));
            return step(desk, w, n, wait + 1, loaded);
        }
        let items = s.history.as_ref().unwrap();
        if n == 0 {
            assert_eq!(items.len(), 4);
            assert_eq!(s.sidebar.interrupted.as_deref(), Some("A.md"));
            assert_eq!(s.v.history("A.md").unwrap().len(), 4);
        } else {
            assert!(s.sidebar.interrupted.is_none());
            if n == 1 {
                assert!(
                    s.status.contains("Восстановлено снимков · 1"),
                    "{}",
                    s.status
                );
            }
            assert_eq!(items.len(), if n == 8 { 2 } else { 5 });
            assert_eq!(s.v.read("A.md").unwrap().text, BASE);
            if n > 1 {
                assert_eq!(s.v.workspace().unwrap().retention, vault::Retention::Week)
            }
            if matches!(n, 3 | 4 | 5 | 7) {
                let candidates = s.sidebar.cleanup.as_ref().unwrap().entries();
                assert_eq!(candidates.len(), 3);
                assert!(candidates.iter().all(|i| !i.draft));
                if n == 4 {
                    let text = s.v.snapshot_text("A.md", &candidates[0]).unwrap();
                    assert_eq!(
                        s.review.as_ref().unwrap().history_text(),
                        Some(text.as_str())
                    );
                }
            } else {
                assert!(s.sidebar.cleanup.is_none())
            }
            if n == 8 {
                let draft = items.iter().find(|i| i.draft).unwrap();
                assert_eq!(
                    s.v.snapshot_text("A.md", draft).unwrap(),
                    "Сохранить черновик"
                );
                assert!(
                    s.status.contains("Удалено старых версий · 3"),
                    "{}",
                    s.status
                );
                PASSED.store(true, Ordering::SeqCst);
                w.remove_window();
                return;
            }
        }
        live_click(MERGE_POINT.with(|p| p.get().1.unwrap()), false, w, cx);
        step(desk, w, n + 1, 0, false)
    });
}
