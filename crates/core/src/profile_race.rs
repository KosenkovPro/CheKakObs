use super::Vault;
use std::{env, fs, process::Command};

const NAME: &str = "Общая.md";
const BASE: &str = "\u{feff}Версия 1\r\n";
const CHILD: &str = "CK_TEST_PROFILE_RACE";

#[test]
fn separate_profiles_serialize_note_changes() {
    if let Some(root) = env::var_os(CHILD) {
        let dir = std::path::PathBuf::from(root);
        assert!(dir.starts_with(env::temp_dir()));
        let mut v = Vault::open(&dir).unwrap();
        let base = v.read(NAME).unwrap();
        assert_eq!(base.text, "Версия 1\n");
        assert!(
            v.save(NAME, &base.rev, "Вторая правка\n")
                .unwrap_err()
                .contains("другом окне")
        );
        assert!(
            v.trash(NAME, &base.rev)
                .unwrap_err()
                .contains("другом окне")
        );
        assert_eq!(fs::read(dir.join(NAME)).unwrap(), BASE.as_bytes());
        // Other notes must stay writable while this one is busy.
        let other = v.read("Другая.md").unwrap();
        v.save(&other.path, &other.rev, "Можно").unwrap();
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("vault");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join(NAME), BASE).unwrap();
    fs::write(dir.join("Другая.md"), "").unwrap();
    let v = Vault::open(&dir).unwrap();
    let rev = v.read(NAME).unwrap().rev;
    let next = v
        .save_checked(NAME, &rev, |_| {
            let child = Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "profile_race::separate_profiles_serialize_note_changes",
                    "--nocapture",
                ])
                .env(CHILD, &dir)
                .env("LOCALAPPDATA", tmp.path().join("other-profile"))
                .status()
                .unwrap();
            assert!(child.success());
            Ok("\u{feff}Версия 2\r\n".into())
        })
        .unwrap();
    assert_eq!(fs::read(dir.join("Другая.md")).unwrap(), "Можно".as_bytes());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    v.save(NAME, &next, "Версия 3\n").unwrap();
    assert_eq!(
        fs::read(dir.join(NAME)).unwrap(),
        "\u{feff}Версия 3\r\n".as_bytes()
    );
}

#[test]
fn same_bytes_at_replaced_path_do_not_inherit_the_claim() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(NAME);
    let moved = dir.path().join("Оригинал.md");
    fs::write(&path, BASE).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let rev = v.read(NAME).unwrap().rev;
    let result = v.save_checked(NAME, &rev, |_| {
        fs::rename(&path, &moved).unwrap();
        fs::write(&path, BASE).unwrap();
        Ok("Не публиковать".into())
    });
    assert!(result.unwrap_err().contains("Конфликт"));
    for p in [&path, &moved] {
        assert_eq!(fs::read(p).unwrap(), BASE.as_bytes());
    }
    v.save(NAME, &rev, "Новая правка").unwrap();
    assert_eq!(fs::read(moved).unwrap(), BASE.as_bytes());
}

#[test]
fn separate_profiles_guard_tree_and_undo() {
    const STAGE: &str = "CK_TEST_MOVE_STAGE";
    const INDEX: &str = "\u{feff}---\r\nkey: 1\r\n---\r\n[[Old/A]]\r\n";
    if let Ok(stage) = env::var(STAGE) {
        let dir = env::current_dir().unwrap();
        assert!(dir.starts_with(env::temp_dir()));
        let mut v = Vault::open(&dir.join("vault")).unwrap();
        let before = v.rename_report();
        let result = if stage.contains("undo") {
            v.undo_moves().map(|_| ())
        } else {
            let plan = if stage.contains("single") {
                v.plan_rename("Old/A.md", "Dest/A.md").unwrap()
            } else if stage.contains("folder") {
                v.plan_rename("Old/", "New/").unwrap()
            } else {
                let files = ["Old/A.md".into(), "Old/Z.md".into()].into_iter().collect();
                v.plan_move_files(&files, "Dest/").unwrap()
            };
            assert!(plan.files().any(|(path, _)| path == "Index.md"));
            v.apply_rename(plan, super::LinkPolicy::Once)
        };
        if stage.starts_with("blocked") {
            assert!(result.unwrap_err().contains("другом окне"));
            assert_eq!(v.rename_report(), before);
            assert!(!v.pending_rename().unwrap());
        } else {
            result.unwrap();
        }
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("vault");
    fs::create_dir_all(dir.join("Old/Nested")).unwrap();
    fs::create_dir(dir.join("Dest")).unwrap();
    for (name, data) in [
        ("Old/A.md", "[start](../Index.md)"),
        ("Old/Z.md", "Последняя"),
        ("Old/Nested/B.md", "Внутри"),
        ("Index.md", INDEX),
    ] {
        fs::write(dir.join(name), data).unwrap();
    }
    let run = |stage: &str| {
        let status = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "profile_race::separate_profiles_guard_tree_and_undo",
                "--nocapture",
            ])
            .env(STAGE, stage)
            .env("LOCALAPPDATA", tmp.path().join("move-profile"))
            .current_dir(tmp.path())
            .status()
            .unwrap();
        assert!(status.success(), "{stage}");
    };
    let blocked = |path: &str, stage: &str| {
        let v = Vault::open(&dir).unwrap();
        let rev = v.read(path).unwrap().rev;
        v.save_checked(path, &rev, |raw| {
            run(stage);
            Ok(raw.to_owned())
        })
        .unwrap();
    };
    for (mode, source, target, folder) in [
        ("single", "Old/A.md", "Dest/A.md", "Dest"),
        ("batch", "Old/Z.md", "Dest/Z.md", "Dest"),
        ("folder", "Old/Nested/B.md", "New/Nested/B.md", "New"),
    ] {
        for path in [source, "Index.md"] {
            blocked(path, &format!("blocked-{mode}"));
            assert!(dir.join("Old/A.md").exists() && dir.join(source).exists());
            assert!(!dir.join(target).exists());
            assert_eq!(fs::read(dir.join("Index.md")).unwrap(), INDEX.as_bytes());
        }
        run(mode);
        let updated = INDEX.replace("Old/", &format!("{folder}/"));
        for path in [target, "Index.md"] {
            blocked(path, "blocked-undo");
            assert!(dir.join(target).exists() && !dir.join(source).exists());
            assert_eq!(fs::read(dir.join("Index.md")).unwrap(), updated.as_bytes());
        }
        run("undo");
        assert_eq!(fs::read(dir.join("Index.md")).unwrap(), INDEX.as_bytes());
        assert!(dir.join(source).exists() && !dir.join(target).exists());
    }
}

#[test]
fn link_replacement_stays_locked_until_the_operation_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(NAME);
    fs::write(&path, BASE).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let original = v.read(NAME).unwrap();
    let mut claim = super::NoteLock::acquire(&path).unwrap();
    let next = v
        .save_claimed(NAME, &original.rev, "[[Ссылка]]\n", &mut claim)
        .unwrap();
    claim.verify(&path).unwrap();
    assert!(
        v.save(NAME, &next, "Конкурент")
            .unwrap_err()
            .contains("другом окне")
    );
    let restored = v
        .save_claimed(NAME, &next, &original.text, &mut claim)
        .unwrap();
    claim.verify(&path).unwrap();
    assert_eq!(restored, original.rev);
    assert_eq!(fs::read(&path).unwrap(), BASE.as_bytes());
    drop(claim);
    v.save(NAME, &restored, "Новый текст").unwrap();
}
