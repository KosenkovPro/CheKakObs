use super::tests::{NOTE, fixture};
use super::*;

fn stop(dir: &Path, point: &str) {
    let exit = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "retention::faults::interrupted_cleanup"])
        .env("CK_EXPIRY_CHILD", dir)
        .env("CK_TEST_INTERRUPT", point)
        .status()
        .unwrap();
    assert_eq!(exit.code(), Some(53), "{point}");
}
fn pending(v: &Vault) -> bool {
    v.history_state(NOTE, HistoryQuery::All, || false)
        .unwrap()
        .1
}
fn versions(v: &Vault) -> Vec<(PathBuf, Vec<u8>, SystemTime)> {
    v.history(NOTE)
        .unwrap()
        .into_iter()
        .map(|s| {
            let bytes = fs::read(&s.source).unwrap();
            (s.source, bytes, s.modified)
        })
        .collect()
}
#[test]
fn interrupted_cleanup() {
    if let Some(dir) = std::env::var_os("CK_EXPIRY_CHILD") {
        let root = Path::new(&dir);
        assert!(root.starts_with(std::env::temp_dir()));
        let v = Vault::open(root).unwrap();
        if std::env::var("CK_TEST_INTERRUPT").unwrap() == "expiry-restore" {
            v.recover_history_cleanup(NOTE).unwrap();
        } else {
            let plan = v.plan_history_cleanup(NOTE, Retention::Week).unwrap();
            v.apply_history_cleanup(&plan).unwrap();
        }
        panic!("missing interruption")
    }
    for (point, missing) in [
        ("expiry-sealed", 0),
        ("expiry-moved", 1),
        ("expiry-removed", 1),
        ("expiry-before-commit", 3),
        ("expiry-committed", 3),
    ] {
        let (root, v) = fixture();
        let mut slot = None;
        v.checkpoint(NOTE, "ещё не сохранено", &mut slot).unwrap();
        let original = fs::read(root.path().join(NOTE)).unwrap();
        let before = versions(&v);
        stop(root.path(), point);
        let reopened = Vault::open(root.path()).unwrap();
        let partial = versions(&reopened);
        assert_eq!(partial.len(), before.len() - missing);
        let committed = point == "expiry-committed";
        assert_eq!(pending(&reopened), !committed);
        assert_eq!(versions(&reopened), partial);
        if committed {
            assert_eq!(reopened.recover_history_cleanup(NOTE).unwrap(), 0);
            assert_eq!(versions(&reopened), partial);
        } else {
            assert!(
                reopened
                    .plan_history_cleanup(NOTE, Retention::Week)
                    .is_err()
            );
            let mut left = missing;
            if point == "expiry-before-commit" {
                stop(root.path(), "expiry-restore");
                left -= 1;
                assert!(pending(&reopened));
            }
            assert_eq!(reopened.recover_history_cleanup(NOTE).unwrap(), left);
            assert_eq!(versions(&reopened), before, "{point}");
            assert_eq!(reopened.recover_history_cleanup(NOTE).unwrap(), 0);
            assert!(!pending(&reopened));
        }
        assert_eq!(fs::read(root.path().join(NOTE)).unwrap(), original);
        slot.unwrap().clear().unwrap();
    }
}

#[test]
fn legacy_stage_is_checked_and_never_overwrites_a_collision() {
    let (_root, v) = fixture();
    let before = versions(&v);
    let source = &before[1].0;
    let stage = source.parent().unwrap().join(".ck-expire-AbC123");
    fs::create_dir(&stage).unwrap();
    let target = stage.join(source.file_name().unwrap());
    fs::rename(source, &target).unwrap();
    fs::write(stage.join("draft-legacy.md"), "draft").unwrap();
    let other = stage.join("foreign.bin");
    fs::write(&other, "external").unwrap();
    assert!(pending(&v));
    fs::write(source, "collision").unwrap();
    assert!(v.recover_history_cleanup(NOTE).is_err());
    assert_eq!(fs::read(source).unwrap(), b"collision");
    assert!(target.exists());
    fs::remove_file(source).unwrap();
    assert_eq!(v.recover_history_cleanup(NOTE).unwrap(), 1);
    assert_eq!(versions(&v), before);
    assert_eq!(fs::read(other).unwrap(), b"external");
    assert_eq!(fs::read(stage.join("draft-legacy.md")).unwrap(), b"draft");
    assert!(!pending(&v));
}

#[test]
fn insufficient_space_and_invalid_journal_never_publish_partial_history() {
    let (root, v) = fixture();
    let before = versions(&v);
    let plan = v.plan_history_cleanup(NOTE, Retention::Week).unwrap();
    WRITE_LIMIT.set(23);
    let failure = v.apply_history_cleanup(&plan);
    WRITE_LIMIT.set(usize::MAX);
    assert!(failure.is_err());
    assert_eq!(versions(&v), before);
    assert!(!pending(&v));
    stop(root.path(), "expiry-before-commit");
    let file = fs::read_dir(&plan.dir)
        .unwrap()
        .flatten()
        .flat_map(|f| rollback::sources(&f.path()).unwrap())
        .next()
        .unwrap();
    let raw = fs::read(&file).unwrap();
    fs::write(&file, &raw[..raw.len() / 2]).unwrap();
    assert!(v.recover_history_cleanup(NOTE).is_err());
    assert_eq!(versions(&v).len(), 1);
    fs::write(&file, raw).unwrap();
    WRITE_LIMIT.set(4);
    let failure = v.recover_history_cleanup(NOTE);
    WRITE_LIMIT.set(usize::MAX);
    assert!(failure.is_err() && pending(&v));
    assert_eq!(v.recover_history_cleanup(NOTE).unwrap(), 3);
    assert_eq!(versions(&v), before);
}
