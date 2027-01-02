use std::{fs, path::Path};
use vault::Vault;
const ORIGINALS: [&str; 8] = [
    "Обзор.md",
    "Архив/А.md",
    "Проекты/А.md",
    "Цикл.md",
    "Ёж 42.md",
    "Доска.canvas",
    "образец.svg",
    "Реестр.base",
];

fn expected() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(
        if std::env::var("CK_SYNTHETIC_CI").as_deref() == Ok("1") {
            "../../target/ci-expected"
        } else {
            "../../../DebugVault/CKObsLab"
        },
    )
}

fn originals() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(
        if std::env::var("CK_SYNTHETIC_CI").as_deref() == Ok("1") {
            "../../target/ci-fixture"
        } else {
            "../../../DebugVault/Originals"
        },
    )
}

fn lab() -> (tempfile::TempDir, Vault) {
    let d = tempfile::tempdir().unwrap();
    let src = originals().canonicalize().unwrap();
    for name in ORIGINALS {
        let input = src.join(name);
        let parent = input.parent().unwrap();
        assert_eq!(parent.canonicalize().unwrap(), parent);
        let meta = input.symlink_metadata().unwrap();
        assert!(meta.is_file() && !meta.is_symlink());
        #[cfg(windows)]
        assert_eq!(input.canonicalize().unwrap(), input);
        let dest = d.path().join(name);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::copy(input, dest).unwrap();
    }
    let v = Vault::open(d.path()).unwrap();
    (d, v)
}
#[test]
fn c06_link_draft_blocks_rewrite_and_undo_but_not_skip() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("ref.md");
    fs::write(&link, "[[old]]").unwrap();
    fs::write(dir.path().join("old.md"), "body").unwrap();
    let mut v = Vault::open(dir.path()).unwrap();
    let plan = v.plan_rename("old.md", "new.md").unwrap();
    assert_eq!(plan.count(), 1);
    let mut slot = None;
    v.checkpoint("ref.md", "draft", &mut slot).unwrap();
    assert!(v.apply_rename(plan, vault::LinkPolicy::Once).is_err());
    assert_eq!(fs::read_to_string(&link).unwrap(), "[[old]]");
    assert!(!dir.path().join("new.md").exists());
    let plan = v.plan_rename("old.md", "new.md").unwrap();
    v.apply_rename(plan, vault::LinkPolicy::Skip).unwrap();
    assert_eq!(fs::read_to_string(&link).unwrap(), "[[old]]");
    v.undo_rename().unwrap();
    slot.take().unwrap().clear().unwrap();
    let plan = v.plan_rename("old.md", "new.md").unwrap();
    v.apply_rename(plan, vault::LinkPolicy::Once).unwrap();
    let updated = fs::read(&link).unwrap();
    v.checkpoint("ref.md", "pending undo", &mut slot).unwrap();
    assert!(v.undo_rename().is_err());
    assert_eq!(fs::read(&link).unwrap(), updated);
    assert!(dir.path().join("new.md").exists());
    slot.unwrap().clear().unwrap();
    v.undo_rename().unwrap();
    assert_eq!(fs::read_to_string(&link).unwrap(), "[[old]]");
}

#[test]
fn c06_late_destination_draft_blocks_folder_move() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("old");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("a.md"), "original").unwrap();
    let dest = dir.path().join("new");
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join("a.md"), "old destination").unwrap();
    let other = Vault::open(dir.path()).unwrap();
    fs::remove_file(dest.join("a.md")).unwrap();
    fs::remove_dir(&dest).unwrap();
    let mut v = Vault::open(dir.path()).unwrap();
    let rev = v.entry_revision("old/").unwrap();
    let plan = v.plan_entry_rename("old/", "new/", &rev).unwrap();
    let mut slot = None;
    other.checkpoint("new/a.md", "other", &mut slot).unwrap();
    let error = v.apply_rename(plan, vault::LinkPolicy::Skip).unwrap_err();
    assert!(error.contains("new/a.md"), "{error}");
    assert_eq!(fs::read(source.join("a.md")).unwrap(), b"original");
    assert!(!dir.path().join("new").exists());
    let drafts = other.history("new/a.md").unwrap();
    assert_eq!(
        other.snapshot_text("new/a.md", &drafts[0]).unwrap(),
        "other"
    );
    slot.unwrap().clear().unwrap();
}

#[test]
fn c01_e01_w04_w05() {
    let (d, v) = lab();
    let all = v.search("", 0);
    assert_eq!(all.len(), 5);
    for p in all {
        let n = v.read(&p).unwrap();
        assert_eq!(v.save(&p, &n.rev, &n.text).unwrap(), n.rev)
    }
    drop(v);
    let src = originals();
    for name in ORIGINALS {
        assert_eq!(
            fs::read(d.path().join(name)).unwrap(),
            fs::read(src.join(name)).unwrap(),
            "{name}"
        );
    }
    let entries = walkdir::WalkDir::new(d.path())
        .into_iter()
        .map(|e| e.unwrap())
        .filter(|e| !e.file_type().is_dir())
        .count();
    assert_eq!(entries, ORIGINALS.len());
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(d.path().join("Доска.canvas")).unwrap()).unwrap();
    let reference: serde_json::Value =
        serde_json::from_slice(&fs::read(expected().join("Доска.canvas")).unwrap()).unwrap();
    assert_eq!(json, reference);
    let board = Vault::open(d.path())
        .unwrap()
        .board("Доска.canvas")
        .unwrap();
    assert_eq!(board.nodes.len(), 2);
    assert_eq!(board.edges.len(), 1);
    let edge = &board.edges[0];
    assert_eq!(
        (edge.from_side, edge.to_side),
        (
            Some(vault::board::Side::Right),
            Some(vault::board::Side::Left)
        )
    );
    assert_eq!(
        (board.index[&edge.from_node], board.index[&edge.to_node]),
        (0, 1)
    );
    assert_eq!(json["nodes"][0]["file"], "Проекты/А.md")
}
#[test]
fn c02_c03_c04_e03_w01_w03() {
    let (_d, v) = lab();
    let n = v.read("Обзор.md").unwrap();
    let links = n
        .links
        .iter()
        .map(|l| v.resolve(&n.path, l))
        .collect::<Vec<_>>();
    assert_eq!(links[0].as_deref(), Some("Архив/А.md"));
    assert_eq!(
        links
            .iter()
            .filter(|x| x.as_deref() == Some("Проекты/А.md"))
            .count(),
        4
    );
    assert_eq!(links[4].as_deref(), Some("Ёж 42.md"));
    assert!(links[5].is_none());
    assert_eq!(v.search("Карта", 0), ["Обзор.md"]);
    let cycle = v.read("Цикл.md").unwrap();
    assert_eq!(v.resolve(&cycle.path, &cycle.links[0]), Some(cycle.path))
}
#[test]
fn c05_c06_c07_e02_e04_e05() {
    use vault::Counts;
    let (d, v) = lab();
    let n = v.read("Обзор.md").unwrap();
    let initial = Counts::note(&n.text);
    assert_eq!((initial.words, initial.utf16), (24, 185));
    fs::rename(d.path().join("Ёж 42.md"), d.path().join("Ёж 44.md")).unwrap();
    let s = n.text.replace("Ёж%2042", "Ёж%2043") + " — тест 🧭";
    let rev = v.save(&n.path, &n.rev, &s).unwrap();
    assert_eq!(Counts::note(&s).utf16, 195);
    assert_eq!(v.read(&n.path).unwrap().text, s);
    let ext = s + "\n\nИзвне LAB37";
    fs::write(d.path().join(&n.path), &ext).unwrap();
    let updated = Counts::note(&v.read(&n.path).unwrap().text);
    assert_eq!((updated.words, updated.utf16), (27, 208));
    assert!(v.changed(&n.path, &rev));
    assert!(v.save(&n.path, &rev, "local").is_err());
    assert_eq!(
        v.read(&n.path).unwrap().text,
        fs::read_to_string(expected().join("Обзор.md")).unwrap()
    );
    assert!(
        Vault::open(d.path())
            .unwrap()
            .resolve(&n.path, "Ёж%2043.md")
            .is_none()
    )
}
#[test]
fn e06_w02() {
    let (d, v) = lab();
    assert_eq!(v.search("маяк", 0).len(), 2);
    assert_eq!(v.search("task-todo:маяк", 0), ["Проекты/А.md"]);
    let n = v.read("Проекты/А.md").unwrap();
    let parent = v.read("Обзор.md").unwrap();
    v.save(&n.path, &n.rev, &n.text.replace("[ ]", "[x]"))
        .unwrap();
    assert!(!v.changed(&parent.path, &parent.rev));
    assert!(v.search("task-todo:маяк", 0).is_empty());
    assert_eq!(v.search("task-done:маяк", 0), std::slice::from_ref(&n.path));
    assert_eq!(
        fs::read(d.path().join(n.path)).unwrap(),
        fs::read(expected().join("Проекты/А.md")).unwrap()
    )
}
#[test]
fn unicode_guard() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.md");
    fs::write(&p, "\u{feff}ё\r\n🧭").unwrap();
    fs::create_dir(d.path().join(".obsidian")).unwrap();
    fs::write(d.path().join(".obsidian/a.md"), "123").unwrap();
    let v = Vault::open(d.path()).unwrap();
    assert_eq!(v.search("", 0), ["a.md"]);
    assert!(v.read("../a.md").is_err());
    let n = v.read("a.md").unwrap();
    v.save("a.md", &n.rev, &(n.text + "е\u{301}")).unwrap();
    assert_eq!(fs::read_to_string(&p).unwrap(), "\u{feff}ё\r\n🧭е\u{301}");
    fs::write(&p, "a\r\nb\n").unwrap();
    assert!(v.read("a.md").is_err());
    fs::write(&p, [0xff, 0xfe]).unwrap();
    assert!(v.read("a.md").is_err())
}
#[test]
fn c08_c09_reopen_and_ignore_plugins() {
    let (d, v) = lab();
    let plugin = d.path().join(".obsidian/plugins/demo");
    fs::create_dir_all(&plugin).unwrap();
    fs::write(plugin.join("main.js"), "throw Error()").unwrap();
    let note = v.read("Обзор.md").unwrap();
    v.save(&note.path, &note.rev, &(note.text.clone() + "\nТест"))
        .unwrap();
    let reopened = Vault::open(d.path()).unwrap();
    let roundtrip = reopened.read(&note.path).unwrap();
    assert_eq!(roundtrip.links, note.links);
    assert_eq!(roundtrip.text, note.text + "\nТест");
    assert_eq!(
        fs::read_to_string(plugin.join("main.js")).unwrap(),
        "throw Error()"
    );
    assert!(Vault::open(&plugin).is_err());
    for p in ["Доска.canvas", "Реестр.base", "образец.svg"] {
        assert_eq!(
            fs::read(d.path().join(p)).unwrap(),
            fs::read(originals().join(p)).unwrap()
        );
    }
}
#[test]
fn readonly_and_missing_file() {
    let (d, v) = lab();
    let n = v.read("Обзор.md").unwrap();
    let p = d.path().join(&n.path);
    let original = fs::metadata(&p).unwrap().permissions();
    let mut ro = original.clone();
    ro.set_readonly(true);
    fs::set_permissions(&p, ro).unwrap();
    assert!(v.save(&n.path, &n.rev, "x").is_err());
    fs::set_permissions(&p, original).unwrap();
    assert!(!v.changed(&n.path, &n.rev));
    fs::rename(&p, d.path().join("moved.md")).unwrap();
    assert!(v.save(&n.path, &n.rev, "x").is_err());
    assert!(!p.exists());
}

#[test]
fn revision_belongs_to_one_file_in_one_vault() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    for dir in [&a, &b] {
        for name in ["one.md", "two.md"] {
            fs::write(dir.path().join(name), "identical").unwrap();
        }
    }
    let first = Vault::open(a.path()).unwrap();
    let second = Vault::open(b.path()).unwrap();
    let rev = first.read("one.md").unwrap().rev;
    for (vault, name) in [(&first, "two.md"), (&second, "one.md")] {
        assert!(vault.save(name, &rev, "wrong target").is_err());
        assert_eq!(vault.read(name).unwrap().text, "identical");
        assert!(vault.changed(name, &rev));
    }
    assert!(!first.changed("one.md", &rev));
}

#[test]
fn qualified_link_never_falls_back_to_an_unrelated_folder() {
    let (d, _) = lab();
    fs::create_dir_all(d.path().join("Архив/Отдел")).unwrap();
    fs::write(d.path().join("Архив/Отдел/План.md"), "other").unwrap();
    let v = Vault::open(d.path()).unwrap();
    assert_eq!(v.resolve("Обзор.md", "Отдел/План"), None);
    assert_eq!(
        v.resolve("Проекты/А.md", "../Ёж%2042.md"),
        Some("Ёж 42.md".into())
    );
    assert_eq!(
        v.resolve("Обзор.md", "%D0%81%D0%B6%2042.md"),
        Some("Ёж 42.md".into())
    );
    assert_eq!(v.resolve("Обзор.md", "#Раздел"), Some("Обзор.md".into()));
    assert_eq!(v.resolve("Обзор.md", ""), None);
}

#[test]
fn history_must_stay_outside_vault() {
    // Change the data directory only for this test in an isolated child process.
    if std::env::var_os("CK_HISTORY_CHILD").is_some() {
        let home = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        let root = home.parent().unwrap();
        let v = Vault::open(root).unwrap();
        let n = v.read("note.md").unwrap();
        let error = v.save(&n.path, &n.rev, "edit").unwrap_err();
        assert!(error.contains("История внутри"));
        assert!(!home.exists());
        assert_eq!(v.read("note.md").unwrap().text, "original");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("note.md"), "original").unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "history_must_stay_outside_vault"])
        .env("CK_HISTORY_CHILD", "1")
        .env("LOCALAPPDATA", dir.path().join("storage"))
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
#[cfg(windows)]
fn windows_denies_replace_while_reader_holds_file() {
    use std::os::windows::fs::OpenOptionsExt;
    const NOTE: &str = "Блокировка.md";
    const EDIT: &str = "Правка 🧭\n";
    const CHILD: &str = "CK_TEST_LOCKED_REPLACE";
    if std::env::var_os(CHILD).is_some() {
        let v = Vault::open(Path::new(".")).unwrap();
        let n = v.read(NOTE).unwrap();
        let mut draft = None;
        v.checkpoint(NOTE, EDIT, &mut draft).unwrap();
        let error = v.save(NOTE, &n.rev, EDIT).unwrap_err();
        assert!(
            error.contains("os error 5)") || error.contains("os error 32)"),
            "{error}"
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(NOTE);
    let original = "\u{feff}До\r\n";
    fs::write(&file, original).unwrap();
    // FILE_SHARE_READ | FILE_SHARE_WRITE, deliberately no FILE_SHARE_DELETE.
    let reader = fs::File::options()
        .read(true)
        .share_mode(3)
        .open(&file)
        .unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .current_dir(dir.path())
        .env(CHILD, "1")
        .args(["--exact", "windows_denies_replace_while_reader_holds_file"])
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(fs::read(&file).unwrap(), original.as_bytes());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    drop(reader);
    let v = Vault::open(dir.path()).unwrap();
    let history = v.history(NOTE).unwrap();
    let draft = history.iter().find(|e| e.draft).unwrap();
    let recovered = v.snapshot_text(NOTE, draft).unwrap();
    assert_eq!(recovered, EDIT);
    v.save(NOTE, &v.read(NOTE).unwrap().rev, &recovered)
        .unwrap();
    assert_eq!(fs::read(&file).unwrap(), "\u{feff}Правка 🧭\r\n".as_bytes());
}

#[test]
fn crash_recovery_and_conflicting_sessions() {
    let (d, mut v) = lab();
    let path = "Проекты/А.md";
    let n = v.read(path).unwrap();
    let mut a = None;
    let mut b = None;
    v.checkpoint(path, "A", &mut a).unwrap();
    v.checkpoint(path, "A2 🧭", &mut a).unwrap();
    v.checkpoint(path, "B", &mut b).unwrap();
    drop(a);
    b.unwrap().clear().unwrap();
    let entries = v.history(path).unwrap();
    assert_eq!(entries.len(), 1);
    let restored = v.snapshot_text(path, &entries[0]).unwrap();
    assert_eq!(restored, "A2 🧭");
    assert!(v.snapshot_text("Обзор.md", &entries[0]).is_err());
    let copy = v.copy_as_new(path, &restored).unwrap();
    assert_eq!(v.read(&copy).unwrap().text, restored);
    assert!(!v.changed(path, &n.rev));
    v.save(path, &n.rev, "external").unwrap();
    assert!(v.save(path, &n.rev, "late").is_err());
    let reopened = Vault::open(d.path()).unwrap();
    let snapshots = reopened.history(path).unwrap();
    let old = snapshots.iter().find(|s| !s.draft).unwrap();
    assert_eq!(reopened.snapshot_text(path, old).unwrap(), n.text);
    assert_eq!(reopened.read(path).unwrap().text, "external");
}

#[test]
fn creation_never_overwrites_or_escapes() {
    let (_d, mut v) = lab();
    for p in [
        "Обзор.md",
        "../escape.md",
        "x/../../a.md",
        ".obsidian/a.md",
        "x.canvas",
        "D:/root.md",
        "foo\\bar.md",
    ] {
        assert!(v.create(p, "bad").is_err(), "{p}");
    }
    v.create("Проекты/План.md", "text").unwrap();
    assert_eq!(v.read("Проекты/План.md").unwrap().text, "text");
}

#[test]
fn quick_switch_excludes_body_and_creation_preserves_names() {
    let (_d, mut v) = lab();
    assert_eq!(v.quick("карта", 0), ["Обзор.md"]);
    assert_eq!(v.quick("доска", 0), ["Доска.canvas"]);
    assert!(
        v.quick_documents("доска", 0, 200, false, true, || false)
            .is_empty()
    );
    assert!(v.quick("маяк", 0).is_empty());
    assert_eq!(v.quick("А.md", 0).len(), 2);
    assert_eq!(v.quick_page("А.md", 1, 1, || false), ["Проекты/А.md"]);
    assert!(v.quick_page("карта", 0, 200, || true).is_empty());
    let first = v.untitled().unwrap();
    let second = v.untitled().unwrap();
    assert_ne!(first, second);
    assert_eq!(v.read(&first).unwrap().text, "")
}

#[test]
fn restored_copy_preserves_original_bom_crlf_and_no_final_newline() {
    let d = tempfile::tempdir().unwrap();
    let raw = "\u{feff}---\r\ncustom: \"007\" # keep\r\n---\r\nПривет 🧭";
    fs::write(d.path().join("A.md"), raw).unwrap();
    let mut v = Vault::open(d.path()).unwrap();
    let n = v.read("A.md").unwrap();
    v.save("A.md", &n.rev, "новая версия").unwrap();
    let saved = v.history("A.md").unwrap();
    let copy = v.restore_copy("A.md", &saved[0]).unwrap();
    assert_eq!(fs::read(d.path().join(copy)).unwrap(), raw.as_bytes());
    assert_eq!(v.read("A.md").unwrap().text, "новая версия");
}

#[test]
fn simultaneous_writers_cannot_both_commit_the_same_revision() {
    let (d, v) = lab();
    let path = "Обзор.md";
    let n = v.read(path).unwrap();
    let second = Vault::open(d.path()).unwrap();
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            barrier.wait();
            v.save(path, &n.rev, "A")
        });
        barrier.wait();
        let other = second.save(path, &n.rev, "B");
        assert_ne!(first.join().unwrap().is_ok(), other.is_ok());
        assert_eq!(
            v.read(path).unwrap().text,
            if other.is_ok() { "B" } else { "A" }
        );
    });
}

#[test]
fn tree_hides_descendants_and_keeps_similar_prefixes() {
    let d = tempfile::tempdir().unwrap();
    for dir in ["one/a", "one/b", "one-more"] {
        fs::create_dir_all(d.path().join(dir)).unwrap();
        fs::write(d.path().join(dir).join("A.md"), "").unwrap();
    }
    let v = Vault::open(d.path()).unwrap();
    let rows = v.tree(&Default::default(), 0);
    assert_eq!(rows.iter().filter(|x| *x == "one/").count(), 1);
    let hidden = v.tree(&["one/".to_string()].into(), 0);
    assert_eq!(hidden, ["one-more/", "one-more/A.md", "one/"]);
    assert_eq!(v.tree(&Default::default(), 2), rows[2..]);
}

#[test]
fn backlinks_include_canvas_but_not_code_or_self() {
    let (d, mut v) = lab();
    let before = fs::read(d.path().join("Доска.canvas")).unwrap();
    v.create(
        "Пример.md",
        "\x60[[Проекты/А]]\x60\n~~~md\n[[Проекты/А]]\n~~~",
    )
    .unwrap();
    let rows = v.backlinks("Проекты/А.md").unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|r| r.path == "Обзор.md" && r.count == 4));
    assert!(rows.iter().any(|r| r.canvas && r.count == 1));
    let report = v
        .mentions("Проекты/А.md", &Default::default(), || false)
        .unwrap();
    assert_eq!(report.linked.len(), rows.len());
    for r in &rows {
        let group = report.linked.iter().find(|g| g.path == r.path).unwrap();
        assert_eq!(group.count, r.count);
        assert_eq!(group.hits.len(), r.count);
        if r.canvas {
            assert_eq!(group.hits[0].card_position(), Some((1, 1)));
        }
    }
    assert!(v.backlinks("Цикл.md").unwrap().is_empty());
    assert!(v.read("Доска.canvas").is_err());
    assert_eq!(before, fs::read(d.path().join("Доска.canvas")).unwrap());
    let body = v.read("Проекты/А.md").unwrap().text;
    assert_eq!(vault::fragment_row(&body, "Проекты/А#Раздел"), Some(0));
    assert_eq!(vault::fragment_row(&body, "Проекты/А#^block-id"), Some(4));
    assert_eq!(vault::link_label("образец.svg|64"), "образец.svg");
    assert_eq!(vault::link_label("Проекты/А|проект"), "проект");
}

#[test]
fn recover_after_parent_folder_disappears() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = "Дела/План.md";
    fs::create_dir(root.join("Дела")).unwrap();
    fs::write(root.join(path), "\u{feff}---\r\nkey: yes\r\n---\r\nold").unwrap();
    let v = Vault::open(root).unwrap();
    let n = v.read(path).unwrap();
    let mut slot = None;
    v.checkpoint(
        path,
        &n.encoded("---\nkey: yes\n---\nчерновик 🧭").unwrap(),
        &mut slot,
    )
    .unwrap();
    drop(slot);
    drop(v);
    fs::rename(root.join("Дела"), root.join("Архив")).unwrap();
    fs::write(root.join("План — копия 1.md"), "existing").unwrap();
    let mut v = Vault::open(root).unwrap();
    let snapshot = v.drafts().unwrap().pop().unwrap();
    assert_eq!(snapshot.path, path);
    let restored = v.recover_draft(&snapshot).unwrap();
    assert_eq!(restored, "План — копия 2.md");
    assert_eq!(
        fs::read_to_string(root.join(restored)).unwrap(),
        "\u{feff}---\r\nkey: yes\r\n---\r\nчерновик 🧭"
    );
    assert!(!root.join("Дела").exists());
    assert_eq!(v.read("Архив/План.md").unwrap().text, n.text);
    assert_eq!(v.read("План — копия 1.md").unwrap().text, "existing");
    assert_eq!(v.drafts().unwrap().len(), 1);
}

#[test]
fn draft_is_bound_to_session_vault_path_and_version() {
    let (_a, mut a) = lab();
    let (_b, mut b) = lab();
    let mut slot = None;
    a.checkpoint("Обзор.md", "initial", &mut slot).unwrap();
    let stale = a.drafts().unwrap().pop().unwrap();
    assert!(b.drafts().unwrap().is_empty());
    assert!(b.recover_draft(&stale).is_err());
    assert!(a.checkpoint("Проекты/А.md", "wrong", &mut slot).is_err());
    a.checkpoint("Обзор.md", "updated", &mut slot).unwrap();
    assert!(a.recover_draft(&stale).is_err());
    let latest = a.drafts().unwrap().pop().unwrap();
    let copy = a.recover_draft(&latest).unwrap();
    assert_eq!(a.read(&copy).unwrap().text, "updated");
    slot.unwrap().clear().unwrap();
    assert!(a.drafts().unwrap().is_empty());
    assert!(a.recover_draft(&latest).is_err());
}

#[test]
fn w02_e06_interactive_embed_and_context() {
    let (dir, v) = lab();
    let parent = dir.path().join("Обзор.md");
    let child = dir.path().join("Проекты/А.md");
    let before = fs::read(&parent).unwrap();
    let original = fs::read_to_string(&child).unwrap();
    let search = |q| v.find(q, 0, false, || false);
    let all = search("маяк");
    assert_eq!((all.files, all.total), (2, 3));
    assert_eq!(v.find("маяк", 0, true, || false).total, 1);
    let filtered = search("path:Проекты маяк");
    assert_eq!((filtered.files, filtered.total), (1, 3));
    let g = &filtered.groups[0];
    assert_eq!(g.path, "Проекты/А.md");
    assert_eq!(g.lines[1].row, 6);
    assert_eq!(g.lines[1].matched, "маяк");
    assert_eq!(search("task-todo:маяк").total, 1);
    let page = v.reading("Обзор.md").unwrap();
    let row = page.iter().find(|r| r.task.is_some()).unwrap();
    assert_eq!(row.depth, 1);
    let task = row.task.as_ref().unwrap();
    assert_eq!(task.path, g.path);
    let undo = v.toggle_task(task).unwrap();
    assert!(v.toggle_task(task).is_err());
    assert_eq!(
        fs::read_to_string(&child).unwrap(),
        original.replacen("- [ ]", "- [x]", 1)
    );
    assert_eq!(search("task-todo:маяк").total, 0);
    assert_eq!(search("task-done:маяк").total, 1);
    v.toggle_task(&undo).unwrap();
    assert_eq!(fs::read_to_string(&child).unwrap(), original);
    assert_eq!(fs::read(&parent).unwrap(), before);
}
#[test]
fn cycles_code_and_stale_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.md");
    let source = "---\n- [ ] skipped\n---\n~~~\n- [ ] skipped\n~~~\n![[b]]\n- [ ] yes";
    fs::write(&file, source).unwrap();
    fs::write(dir.path().join("b.md"), "![[a]]").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    assert_eq!(v.find("task-todo:", 0, false, || false).total, 1);
    let lines = v.reading("a.md").unwrap();
    assert!(lines.len() < 12);
    let tasks = lines
        .iter()
        .filter_map(|l| l.task.as_ref())
        .collect::<Vec<_>>();
    assert_eq!(tasks.len(), 1);
    fs::write(&file, "external").unwrap();
    assert!(v.toggle_task(tasks[0]).is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), "external");
}

#[test]
fn ambiguous_embed_is_not_editable_and_uppercase_undo_is_exact() {
    let (dir, mut v) = lab();
    v.create("Short.md", "![[А]]").unwrap();
    assert!(
        v.reading("Short.md")
            .unwrap()
            .iter()
            .all(|l| l.task.is_none())
    );
    let raw = "\u{feff}---\r\ntags: [тест]\r\n---\r\n- [X] дело";
    v.create("Done.md", raw).unwrap();
    let t = v.reading("Done.md").unwrap().pop().unwrap().task.unwrap();
    let undo = v.toggle_task(&t).unwrap();
    v.toggle_task(&undo).unwrap();
    assert_eq!(fs::read_to_string(dir.path().join("Done.md")).unwrap(), raw);
}

#[test]
fn graph_w03_index_filters_depth_and_offsets() {
    use vault::graph::{Kind, Options};
    let (d, v) = lab();
    let before = fs::read(d.path().join("Обзор.md")).unwrap();
    let index = v.link_index().unwrap();
    let n = v.read("Обзор.md").unwrap();
    for r in index
        .links
        .iter()
        .filter(|r| index.nodes[r.from].path == n.path)
    {
        if let Some(offset) = r.offset {
            assert!(n.text[offset..].starts_with(&r.raw))
        }
    }
    assert!(index.links.iter().any(|l| l.raw == "А" && l.ambiguous));
    assert!(
        index
            .nodes
            .iter()
            .any(|n| n.kind == Kind::Missing && n.path == "Фантом")
    );
    assert!(
        index
            .nodes
            .iter()
            .any(|n| n.kind == Kind::Tag && n.path == "#проба")
    );
    assert!(
        index
            .nodes
            .iter()
            .any(|n| n.kind == Kind::Tag && n.path == "#город/тест")
    );
    let mut o = Options::default();
    let layout = index.layout(&o, || false);
    assert_eq!((layout.nodes.len(), layout.edges.len()), (7, 5));
    assert_ne!(layout.frames.first(), layout.frames.last());
    assert_eq!(layout.frames.len(), 80);
    assert!(layout.edges.iter().any(|e| e.2 == 4));
    o.local = Some("Проекты/А.md".into());
    let local = index.layout(&o, || false);
    assert_eq!(local.nodes.len(), 3);
    o.depth = 2;
    assert_eq!(index.layout(&o, || false).nodes.len(), 6);
    o.existing_only = true;
    assert_eq!(index.layout(&o, || false).nodes.len(), 5);
    o.tags = true;
    o.attachments = true;
    let expanded = index.layout(&o, || false);
    assert!(
        expanded
            .nodes
            .iter()
            .any(|v| index.nodes[v.id].path == "образец.svg")
    );
    assert_eq!(fs::read(d.path().join("Обзор.md")).unwrap(), before);
    assert!(v.index_until(|| true).is_err());
}

#[test]
fn e02_single_property_keeps_all_other_bytes() {
    let (d, v) = lab();
    let path = "Обзор.md";
    let p = d.path().join(path);
    let original = format!(
        "\u{feff}{}",
        fs::read_to_string(&p).unwrap().replace('\n', "\r\n")
    );
    fs::write(&p, &original).unwrap();
    let mut note = v.read(path).unwrap();
    let fields = vault::properties::fields(&note.text).unwrap();
    assert_eq!(fields.len(), 4);
    assert_eq!(fields[3].values[0].text, "007");
    let (span, token) = vault::properties::edit(&note.text, "date", 0, "2028-02-29").unwrap();
    note.text.replace_range(span, &token);
    v.save(path, &note.rev, &note.text).unwrap();
    assert_eq!(
        fs::read(&p).unwrap(),
        original.replacen("2026-12-15", "2028-02-29", 1).as_bytes()
    );
}

#[test]
fn property_queries_distinguish_empty_scalar_sequence_and_quotes() {
    let dir = tempfile::tempdir().unwrap();
    for (name, value) in [("A", ""), ("B", "[]"), ("C", "\"\"")] {
        fs::write(
            dir.path().join(format!("{name}.md")),
            format!("---\nstatus: {value}\n---\n[aliases]\n"),
        )
        .unwrap();
    }
    fs::write(dir.path().join("D.md"),"\u{feff}---\r\naliases:\r\n  - 'А, Б' # скрыто\r\n  - Друг\r\ncustom: \"007\" # сохранить\r\n---\r\n").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let find = |term| v.find(term, 0, false, || false);
    assert_eq!(find("[status]").files, 3);
    assert_eq!(find("[status:null]").files, 1);
    assert_eq!(find("[status:null]").groups[0].path, "A.md");
    assert_eq!(find("[status:\"\"]").groups[0].path, "C.md");
    assert_eq!(find("[aliases]").files, 1);
    let list = find("[aliases:\"а, б\"]");
    assert_eq!(list.groups[0].lines[0].row, 2);
    assert_eq!(list.groups[0].lines[0].matched, "'А, Б'");
    assert_eq!(find("path:D [custom:007]").files, 1);
    assert_eq!(find("[custom:7]").files, 0);
    assert_eq!(v.find("[aliases:друг]", 0, true, || false).files, 0);
    assert_eq!(v.quick("А, Б", 0), ["D.md"]);
    assert!(v.quick("скрыто", 0).is_empty());
}

#[test]
fn nested_tag_catalog_search_and_graph_agree() {
    let dir = tempfile::tempdir().unwrap();
    let a = "\u{feff}---\r\ntags:\r\n  - Город/Центр # подпись\r\n  - тест\r\ncustom: \"#мимо\"\r\n---\r\n#ГОРОД/центр и #город/юг #🧭 #123\r\n\x60#мимо\x60 <!-- #мимо --> %% #мимо %% [[Текст #мимо]] [x](#мимо)\r\n~~~\r\n#мимо\r\n~~~";
    fs::write(dir.path().join("A.md"), a).unwrap();
    fs::write(dir.path().join("B.md"), "#город #город/Центр #новый").unwrap();
    fs::write(dir.path().join("C.md"), "#городок").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    assert!(v.tag_catalog(|| true).is_none());
    let cat = v.tag_catalog(|| false).unwrap();
    let tree = cat.rows(true, true, &Default::default());
    assert_eq!(
        (tree[0].name.as_str(), tree[0].count, tree[0].branch),
        ("Город", 2, true)
    );
    assert_eq!(
        (tree[1].key.as_str(), tree[1].count, tree[1].depth),
        ("город/центр", 2, 1)
    );
    let folded = cat.rows(true, false, &cat.branches());
    assert!(!folded.iter().any(|r| r.depth != 0));
    let flat = cat.rows(false, true, &Default::default());
    assert_eq!(flat.iter().find(|r| r.key == "город").unwrap().count, 1);
    let exact = v.find("tag:#город", 0, true, || false);
    assert_eq!((exact.files, exact.total), (2, 3));
    let find = |term| v.find(term, 0, false, || false);
    let result = find("tag:#город");
    assert_eq!((result.files, result.total), (2, 5));
    assert_eq!(result.groups[0].lines[0].row, 2);
    assert_eq!(result.groups[0].lines[1].row, 6);
    assert_eq!(find("tag:город/ЦЕНТР tag:#тест").files, 1);
    assert_eq!(find("tag:мимо").files, 0);
    assert_eq!(find("tag:🧭").files, 1);
    assert!(flat.iter().all(|r| r.name != "123" && r.name != "мимо"));
    let graph = v.link_index().unwrap();
    assert_eq!(
        graph
            .nodes
            .iter()
            .filter(|n| n.path.to_lowercase() == "#город/центр")
            .count(),
        1
    );
    assert_eq!(fs::read_to_string(dir.path().join("A.md")).unwrap(), a);
}

#[test]
fn originals_tag_search() {
    let (_d, v) = lab();
    let tags = v.tag_catalog(|| false).unwrap();
    assert_eq!(tags.rows(true, false, &Default::default()).len(), 3);
    assert_eq!(tags.rows(false, false, &Default::default()).len(), 2);
    assert_eq!(
        v.find("tag:город", 0, false, || false).groups[0].path,
        "Проекты/А.md"
    );
    assert_eq!(
        v.find("tag:#проба", 0, false, || false).groups[0].path,
        "Обзор.md"
    );
}

#[test]
fn paragraph_spacing_is_shared_only_by_blank_rows_between_prose() {
    let d = tempfile::tempdir().unwrap();
    let raw = "# Title\n\none\ncontinued\n\n\ntwo\n\n- list\n\n~~~\ncode\n\nmore\n~~~\n\nlast";
    fs::write(d.path().join("A.md"), raw).unwrap();
    let v = Vault::open(d.path()).unwrap();
    let rows = v.reading("A.md").unwrap();
    let gaps: Vec<_> = rows
        .iter()
        .filter(|line| line.layout.paragraph_gap_rows != 0)
        .map(|line| (line.source_row, line.layout.paragraph_gap_rows))
        .collect();
    assert_eq!(gaps, [(4, 2), (5, 2)]);
}

#[test]
fn reading_tag_ranges_follow_rendered_text() {
    let d = tempfile::tempdir().unwrap();
    let raw = "---\ntags: [проект]\n---\n# Раздел\n#город/тест\n- [ ] **Задача** #город/тест и #🧭\n~~~\n#пример\n~~~";
    fs::write(d.path().join("A.md"), raw).unwrap();
    let v = Vault::open(d.path()).unwrap();
    let rows = v.reading("A.md").unwrap();
    assert!(rows[0].heading);
    assert_eq!(rows[0].text, "Раздел");
    assert!(!rows[1].heading);
    assert_eq!(rows[1].text, "#город/тест");
    assert!(rows[2].task.is_some());
    assert_eq!(rows[2].spans.len(), 2);
    for (r, action) in &rows[2].spans {
        let vault::Inline::Tag(name) = action else {
            panic!()
        };
        assert_eq!(&rows[2].text[r.clone()], format!("#{name}"));
        assert!(r.start > 3);
    }
    let example = rows.iter().find(|r| r.source_row == 7).unwrap();
    assert!(example.code.is_some() && example.spans.is_empty());
    assert_eq!(example.text, "#пример");
    assert_eq!(fs::read_to_string(d.path().join("A.md")).unwrap(), raw);
}
#[test]
fn reading_links_and_tags_have_independent_actions() {
    let (_d, v) = lab();
    let rows = v.reading("Обзор.md").unwrap();
    let line = &rows[0];
    assert_eq!(line.spans.len(), 4);
    assert_eq!(&line.text[line.spans[1].0.clone()], "проект");
    assert_eq!(&rows[2].text[rows[2].spans[0].0.clone()], "Пробел");
    let d = tempfile::tempdir().unwrap();
    fs::create_dir(d.path().join("п")).unwrap();
    fs::write(d.path().join("A.md"), "![[п/B]]").unwrap();
    fs::write(
        d.path().join("п/B.md"),
        "- [ ] #да [[C|цель]] [ещё](C.md) `[[B]]` #нет",
    )
    .unwrap();
    fs::write(d.path().join("п/C.md"), "").unwrap();
    let v = Vault::open(d.path()).unwrap();
    let rows = v.reading("A.md").unwrap();
    let line = &rows[1];
    assert!(line.task.is_some());
    assert_eq!(
        line.spans
            .iter()
            .map(|(r, _)| &line.text[r.clone()])
            .collect::<Vec<_>>(),
        ["#да", "цель", "ещё", "#нет"]
    );
    for (_, action) in &line.spans[1..3] {
        let vault::Inline::Link { from, target } = action else {
            panic!()
        };
        assert_eq!(v.resolve(from, target).as_deref(), Some("п/C.md"));
    }
}

#[test]
fn short_links_allow_explicit_choice_without_guessing_an_embed() {
    let (_d, mut v) = lab();
    let targets = v.link_targets("Обзор.md", "А#Раздел|текст");
    assert_eq!(targets.len(), 2);
    assert!(targets.contains(&"Проекты/А.md".to_string()));
    assert!(targets.contains(&"Архив/А.md".to_string()));
    assert_eq!(v.link_targets("Проекты/А.md", "А")[0], "Проекты/А.md");
    assert_eq!(
        v.link_targets("Обзор.md", "Проекты/А#Раздел"),
        ["Проекты/А.md"]
    );
    assert_eq!(v.link_targets("Обзор.md", "Проекты%2FА"), ["Проекты/А.md"]);
    assert_eq!(v.link_targets("Проекты/А.md", "#Раздел"), ["Проекты/А.md"]);
    assert!(v.link_targets("Обзор.md", "Фантом").is_empty());
    v.create("Short.md", "![[А|подпись]]").unwrap();
    let page = v.reading("Short.md").unwrap();
    assert_eq!(page.len(), 1);
    let vault::Inline::Link { from, target } = &page[0].spans[0].1 else {
        panic!()
    };
    assert_eq!(v.link_targets(from, target), targets);
    assert!(page[0].task.is_none());
}

#[test]
fn embedded_section_and_block_keep_original_rows_and_revisions() {
    let d = tempfile::tempdir().unwrap();
    let raw = "---\ntags: [тест]\n---\n# Родитель\n## Раздел\n- [ ] цель #тег ^дело-1\n### Ниже\nтекст\n## Другой\n- [ ] лишнее\n";
    let raw = raw.replace("дело-1", "todo-1").replace('\n', "\r\n");
    fs::write(d.path().join("Источник.md"), &raw).unwrap();
    let parent = "![[Источник#Родитель#раздел|Часть]]\n![[Источник#^todo-1]]\n![[Источник#Нет]]";
    fs::write(d.path().join("А.md"), parent).unwrap();
    let v = Vault::open(d.path()).unwrap();
    let page = v.reading("А.md").unwrap();
    assert_eq!(page[0].text, "Часть");
    assert_eq!(
        page.iter()
            .filter(|l| l.depth == 1)
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>(),
        ["Раздел", "☐  цель #тег", "Ниже", "текст", "☐  цель #тег"]
    );
    assert!(page.last().unwrap().text.starts_with("Фрагмент не найден"));
    let tasks = page
        .iter()
        .filter_map(|l| l.task.as_ref())
        .collect::<Vec<_>>();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[1].row, 5);
    let inverse = v.toggle_task(tasks[1]).unwrap();
    assert!(v.toggle_task(tasks[0]).is_err());
    assert_eq!(
        fs::read_to_string(d.path().join("Источник.md")).unwrap(),
        raw.replacen("[ ]", "[x]", 1)
    );
    v.toggle_task(&inverse).unwrap();
    assert_eq!(
        fs::read_to_string(d.path().join("Источник.md")).unwrap(),
        raw
    );
    assert_eq!(fs::read_to_string(d.path().join("А.md")).unwrap(), parent);
}

#[test]
fn fragment_excludes_code_frontmatter_and_unrelated_sections() {
    let raw = "---\n# Заголовок\n---\n~~~\n# Заголовок\n~~~\n#Заголовок\n# Заголовок\n- один\n- два\n\n^list\n# Следующий\n![[#Заголовок]]";
    assert_eq!(vault::fragment_row(raw, "#Заголовок"), Some(7));
    assert_eq!(vault::fragment_row(raw, "#^list"), Some(8));
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("a.md"), raw).unwrap();
    fs::write(d.path().join("b.md"), "![[a#^list]]").unwrap();
    let v = Vault::open(d.path()).unwrap();
    let page = v.reading("b.md").unwrap();
    assert_eq!(page.len(), 3);
    assert_eq!(page[2].text, "- два");
    let page = v.reading("a.md").unwrap();
    assert_eq!(page.iter().filter(|l| l.depth == 1 && l.heading).count(), 1);
    assert!(!page.iter().any(|l| l.depth > 0 && l.text == "Следующий"));
}

#[cfg(windows)]
#[test]
fn long_profile_keeps_drafts_and_snapshots() {
    if std::env::var_os("CK_TEST_LONG_PROFILE").is_none() {
        let home = tempfile::tempdir().unwrap();
        let profile = home.path().join("профиль".repeat(16));
        fs::create_dir_all(&profile).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "long_profile_keeps_drafts_and_snapshots"])
            .env("CK_TEST_LONG_PROFILE", "1")
            .env("LOCALAPPDATA", profile)
            .status()
            .unwrap();
        assert!(result.success());
        return;
    }
    let (_d, v) = lab();
    let path = "Обзор.md";
    let n = v.read(path).unwrap();
    let mut slot = None;
    v.checkpoint(path, "первая", &mut slot).unwrap();
    v.checkpoint(path, "вторая", &mut slot).unwrap();
    v.save(path, &n.rev, "итог").unwrap();
    let history = v.history(path).unwrap();
    assert_eq!(history.len(), 2);
    for item in history {
        let expected = if item.draft {
            "вторая"
        } else {
            n.text.as_str()
        };
        assert_eq!(v.snapshot_text(path, &item).unwrap(), expected);
    }
    slot.unwrap().clear().unwrap();
    assert_eq!(v.history(path).unwrap().len(), 1);
}

#[test]
fn live_embeds_track_nested_revisions_and_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let parent = "![[B]]\n![[C#^item]]";
    let mid = "![[C#План]]";
    let child = "# План\n- [ ] первая #один ^item";
    let external = "# План\n- [ ] вторая #ново ^item";
    assert_eq!(child.len(), external.len());
    fs::write(root.join("A.md"), parent).unwrap();
    fs::write(root.join("B.md"), mid).unwrap();
    fs::write(root.join("C.md"), child).unwrap();
    let v = Vault::open(root).unwrap();
    let initial = v.reading_page("A.md", None).unwrap();
    assert!(!initial.sources.changed(&v));
    let stale = initial
        .lines
        .iter()
        .find_map(|line| line.task.clone())
        .unwrap();
    fs::write(root.join("C.md"), external).unwrap();
    assert!(initial.sources.changed(&v));
    let updated = v.reading_page("A.md", Some(&initial.sources)).unwrap();
    assert_eq!(updated.changed_tags.len(), 1);
    assert_eq!(updated.changed_tags[0].0, "C.md");
    assert_eq!(
        updated
            .lines
            .iter()
            .filter(|l| l.text.contains("вторая"))
            .count(),
        2
    );
    assert!(!updated.sources.changed(&v));
    assert!(v.toggle_task(&stale).is_err());
    assert_eq!(fs::read_to_string(root.join("C.md")).unwrap(), external);
    for invalid in [vec![0xff], b"a\r\nb\nc".to_vec()] {
        fs::write(root.join("C.md"), &invalid).unwrap();
        assert!(updated.sources.changed(&v));
        let broken = v.reading_page("A.md", Some(&updated.sources)).unwrap();
        assert!(broken.lines.iter().all(|l| l.task.is_none()));
        assert!(!broken.sources.changed(&v));
        assert_eq!(fs::read(root.join("C.md")).unwrap(), invalid);
        fs::write(root.join("C.md"), child).unwrap();
        assert!(broken.sources.changed(&v));
    }
    fs::remove_file(root.join("C.md")).unwrap();
    assert!(initial.sources.changed(&v));
    let next = v.rescan(&["A.md".into()]).unwrap().unwrap();
    let page = next.reading_page("A.md", Some(&initial.sources)).unwrap();
    assert!(page.lines.iter().all(|l| l.task.is_none()));
    fs::write(root.join("B.md"), "замена").unwrap();
    assert!(page.sources.changed(&next));
    assert_eq!(fs::read_to_string(root.join("A.md")).unwrap(), parent);
}

#[test]
fn outline_uses_source_rows_and_section_boundaries() {
    let text = "---\n# скрыто\n---\n# Один\n#тег\n~~~md\n## пропустить\n~~~\n### Часть ##\nтекст\n# Два\n##\tЧасть\n####### лишний\n### C#";
    let rows = vault::outline(text);
    assert_eq!(
        rows.iter()
            .map(|h| (h.row, h.end, h.depth, h.title.as_str()))
            .collect::<Vec<_>>(),
        [
            (3, 10, 0, "Один"),
            (8, 10, 1, "Часть"),
            (10, 14, 0, "Два"),
            (11, 14, 1, "Часть"),
            (13, 14, 2, "C#")
        ]
    );
    assert_eq!(vault::fragment_row(text, "#Один#Часть"), Some(8));
    assert_eq!(vault::fragment_row(text, "#Два#часть"), Some(11));
    assert_eq!(vault::fragment_row(text, "#пропустить"), None);
}

#[test]
fn nested_links_follow_renamed_and_reordered_parents() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("A.md");
    let src = "# Old\n[[#Old#Item#Quoted|caption]]\n## Item\n> ### Quoted\n\n- ### Listed\n\n# New\n## Anchor\n[read](A.md#Old#Item#Listed)\n# Tail";
    fs::write(&file, src).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let edit = v
        .rename_local_heading("A.md", src, &[(0..0, false)], "Renamed")
        .unwrap();
    let mut renamed = src.to_owned();
    renamed.replace_range(edit.range, &edit.text);
    assert_eq!(renamed, src.replace("Old", "Renamed"));
    let options = vault::SectionDrop {
        update_local_links: true,
        ..Default::default()
    };
    let plan = v
        .plan_outline_drop("A.md", &renamed, 2, 8, options)
        .unwrap();
    renamed.replace_range(plan.edit.range, &plan.edit.text);
    assert!(renamed.contains("[[#New#Item#Quoted|caption]]"));
    assert!(renamed.contains("[read](A.md#New#Item#Listed)"));
    for title in ["Quoted", "Listed"] {
        let row = vault::fragment_row(&renamed, &format!("#New#Item#{title}")).unwrap();
        assert!(renamed.lines().nth(row as usize).unwrap().ends_with(title));
    }
    assert_eq!(fs::read_to_string(file).unwrap(), src);
}

#[test]
fn section_drop_preserves_local_destinations_across_the_edit() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("A.md");
    let prefix = "---\nexample: '[[#Old#Item]]'\n---\n# Old\n";
    let src = format!(
        "{prefix}[[#Old#Item|caption]]\n## Item\n[read](A.md#Old#Item)\n# New\n## Anchor\n`[[#Old#Item]]` [[#Item]]\n# Tail\n![[#Old#Item]]"
    );
    fs::write(&file, &src).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let before = v.read("A.md").unwrap();
    let options = vault::SectionDrop {
        update_local_links: true,
        ..Default::default()
    };
    let plan = v.plan_outline_drop("A.md", &src, 5, 8, options).unwrap();
    let mut buffer = src.clone();
    buffer.replace_range(plan.edit.range, &plan.edit.text);
    assert_eq!(fs::read_to_string(&file).unwrap(), src);
    assert!(buffer[plan.edit.selections[0].0.start..].starts_with("## Item"));
    let change = v.drop_section("A.md", &before.rev, 5, 8, options).unwrap();
    assert_eq!(change.note.text, buffer);
    assert_eq!(
        buffer,
        format!(
            "{prefix}[[#New#Item|caption]]\n# New\n## Anchor\n`[[#Old#Item]]` [[#Item]]\n## Item\n[read](A.md#New#Item)\n# Tail\n![[#New#Item]]"
        )
    );
}

#[test]
fn section_drop_rejects_indistinguishable_new_destinations() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("A.md");
    let src = "# Old\n## Item\n# New\n## Item\n[[#Old#Item]]";
    fs::write(&file, src).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let before = v.read("A.md").unwrap();
    let options = vault::SectionDrop {
        update_local_links: true,
        ..Default::default()
    };
    assert!(v.drop_section("A.md", &before.rev, 1, 3, options).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), src);
}

#[test]
fn section_drop_updates_editor_span_and_preserves_disk_format() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("A.md");
    let prefix = "\u{feff}---\r\ncode: '007' # сохранить\r\n---\r\n# План\r\n";
    let original = format!("{prefix}## Тема\r\n### Детали\r\n# Итог\r\nфинал");
    fs::write(&file, &original).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let before = v.read("A.md").unwrap();
    assert!(v.drop_section("A.md", &before.rev, 4, 6, false).is_err());
    assert!(v.drop_section("A.md", &before.rev, 4, 5, true).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    let change = v.drop_section("A.md", &before.rev, 4, 6, true).unwrap();
    let mut buffer = before.text.clone();
    assert_eq!(change.range.len(), change.inserted.len() + 2);
    buffer.replace_range(change.range, &change.note.text[change.inserted]);
    assert_eq!(buffer, change.note.text);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        format!("{prefix}# Итог\r\nфинал\r\n# Тема\r\n## Детали")
    );
    assert!(v.drop_section("A.md", &before.rev, 6, 4, true).is_err());
    v.save("A.md", &change.note.rev, &before.text).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn section_drag_moves_subtree_preserves_bytes_and_checks_revision() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("A.md");
    let prefix = "\u{feff}---\r\ncode: '007' # сохранить\r\n---\r\nВступление\r\n";
    let first = "# План\r\n- [ ] дело ^item\r\n## Детали\r\n[[Б|текст]]\r\n~~~\r\n# код\r\n~~~";
    let second = "# План\r\n🧭 #маяк";
    for tail in ["", "\r\n", "\r\n\r\n"] {
        let original = format!("{prefix}{first}\r\n\r\n{second}{tail}");
        fs::write(&file, &original).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let before = v.read("A.md").unwrap();
        let change = v.move_section("A.md", &before.rev, 4, 12).unwrap();
        assert_eq!(change.row, 7);
        assert_eq!(change.order.destination(), 1);
        assert_eq!([0, 1, 2, 3].map(|i| change.order.remap(i)), [1, 2, 0, 3]);
        let mut simulated = before.text.clone();
        simulated.replace_range(
            change.range.clone(),
            &change.note.text[change.range.clone()],
        );
        assert_eq!(simulated, change.note.text);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            format!("{prefix}{second}\r\n\r\n{first}{tail}")
        );
        assert!(v.move_section("A.md", &before.rev, 4, 7).is_err());
        let undo = v.move_section("A.md", &change.note.rev, 7, 4).unwrap();
        assert_eq!(undo.row, 4);
        assert_eq!(undo.order, change.order.inverse());
        assert_eq!(undo.order.inverse(), change.order);
        assert_eq!([0, 1, 2, 3].map(|i| undo.order.remap(i)), [2, 0, 1, 3]);
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
        assert!(v.move_section("A.md", &undo.note.rev, 4, 6).is_err());
        assert!(v.move_section("A.md", &undo.note.rev, 4, 9).is_err());
        assert!(v.move_section("A.md", &undo.note.rev, 4, 4).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
    }
}

#[test]
fn section_drag_rejects_malformed_fences_and_external_edits() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("A.md");
    let raw = "# А\nтекст\n# Б\n~~~\nпример";
    fs::write(&file, raw).unwrap();
    let v = Vault::open(d.path()).unwrap();
    let n = v.read("A.md").unwrap();
    assert!(v.move_section("A.md", &n.rev, 2, 0).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    fs::write(&file, "# А\nдругое\n# Б").unwrap();
    assert!(v.move_section("A.md", &n.rev, 0, 2).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "# А\nдругое\n# Б");
    assert!(v.history("A.md").unwrap().is_empty());
}

#[test]
fn setext_structure_reading_and_links_share_source_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let raw = "---\ntitle: Тест\n---\nГлава 🧭\n===\n\nПлан\nработ\n---\nЗадача ^todo\n\n   ## Итог ###\n\n> Цитата\n> ===\n\n    # Код\n\n~~~\nПример\n---\n~~~\n\n# Финал";
    let rows = vault::outline(raw);
    assert_eq!(
        rows.iter()
            .map(|h| (h.row, h.end, h.underline, h.title.as_str()))
            .collect::<Vec<_>>(),
        [
            (3, 23, Some(4), "Глава 🧭"),
            (6, 11, Some(8), "План работ"),
            (11, 23, None, "Итог"),
            (23, 24, None, "Финал")
        ]
    );
    assert_eq!(vault::fragment_row(raw, "#Глава 🧭#План%20работ"), Some(6));
    assert_eq!(vault::fragment_row(raw, "#^todo"), Some(9));
    fs::write(dir.path().join("A.md"), raw).unwrap();
    fs::write(dir.path().join("B.md"), "![[A#Глава 🧭#План работ]]").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let page = v.reading_page("A.md", None).unwrap();
    assert_eq!(
        page.lines
            .iter()
            .filter(|l| l.heading)
            .map(|l| (l.source_row, l.heading_level, l.text.as_str()))
            .collect::<Vec<_>>(),
        [
            (3, 1, "Глава 🧭"),
            (6, 2, "План"),
            (7, 2, "работ"),
            (11, 2, "Итог"),
            (23, 1, "Финал")
        ]
    );
    let embedded = v.reading_page("B.md", None).unwrap();
    assert_eq!(embedded.lines[0].text, "A#Глава 🧭#План работ");
    assert_eq!(
        embedded
            .lines
            .iter()
            .map(|l| (l.depth, l.source_row))
            .collect::<Vec<_>>(),
        [(0, 0), (1, 6), (1, 7), (1, 9), (1, 10)]
    );
    assert_eq!(fs::read_to_string(dir.path().join("A.md")).unwrap(), raw);
}

#[test]
fn setext_move_preserves_markers_and_refuses_paragraph_capture() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("A.md");
    let raw = "Глава\n=====\nТекст\n\n# Два\nАбзац";
    fs::write(&file, raw).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let n = v.read("A.md").unwrap();
    let result = v.move_section("A.md", &n.rev, 0, 4).unwrap();
    assert_eq!(result.note.text, "# Два\nАбзац\n\nГлава\n=====\nТекст");
    let raw = "Глава\n=====\nТекст\n# Два\nАбзац";
    fs::write(&file, raw).unwrap();
    let n = v.read("A.md").unwrap();
    assert!(v.move_section("A.md", &n.rev, 0, 3).is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), raw);
}

#[test]
fn formatted_headings_links_and_tasks_keep_byte_ranges() {
    use vault::Format::*;
    let d = tempfile::tempdir().unwrap();
    let raw = "---\ntitle: Проверка\n---\n# **План 🗺** и _дела_ ###\n\nШаг [[A|первый]]\n----\n- [ ] **[[A|Сверить 🧭]]** и ~~старое~~ #дела\n***важно*** и `**как есть**`\n\n**две\nстроки** и ещё\n\n**без пары";
    fs::write(d.path().join("A.md"), raw).unwrap();
    let v = Vault::open(d.path()).unwrap();
    let tree = vault::outline(raw);
    assert_eq!(tree[0].title, "План 🗺 и дела");
    assert_eq!(tree[1].title, "Шаг первый");
    assert_eq!(
        vault::fragment_row(raw, "#План 🗺 и дела#Шаг первый"),
        Some(5)
    );
    assert_eq!(vault::fragment_row(raw, "#**План 🗺** и _дела_"), Some(3));
    let rows = v.reading("A.md").unwrap();
    let row = |i| rows.iter().find(|r| r.source_row == i).unwrap();
    let formats = |i| {
        row(i)
            .formats
            .iter()
            .map(|(r, f)| (&row(i).text[r.clone()], *f))
            .collect::<Vec<_>>()
    };
    assert_eq!(row(3).text, tree[0].title);
    assert_eq!(row(5).text, tree[1].title);
    assert_eq!(formats(3), [("План 🗺", Strong), ("дела", Emphasis)]);
    assert_eq!(formats(7), [("Сверить 🧭", Strong), ("старое", Strike)]);
    assert_eq!(
        row(7)
            .spans
            .iter()
            .map(|(r, _)| &row(7).text[r.clone()])
            .collect::<Vec<_>>(),
        ["Сверить 🧭", "#дела"]
    );
    assert_eq!(row(8).text, "важно и **как есть**");
    assert!(formats(8).contains(&("важно", Strong)));
    assert!(formats(8).contains(&("важно", Emphasis)));
    assert!(formats(8).contains(&("**как есть**", Code)));
    assert_eq!(formats(10), [("две", Strong)]);
    assert_eq!(formats(11), [("строки", Strong)]);
    assert_eq!(row(13).text, "**без пары");
    assert_eq!(fs::read_to_string(d.path().join("A.md")).unwrap(), raw);
}

#[test]
fn code_ranges_protect_nested_backticks_indentation_and_multiline_literals() {
    let dir = tempfile::tempdir().unwrap();
    let raw = "🧭 ``a ` [[A]] #skip`` [[A|да]]\n\n    [[A]] **пример**\n    - [ ] код\n\n`начало\n[[A]]\nконец`\n\n> ~~~\n> [[A]] #skip\n> ~~~\n\n- [ ] задача #ok";
    fs::write(dir.path().join("B.md"), raw).unwrap();
    fs::write(dir.path().join("A.md"), "цель").unwrap();
    let mut v = Vault::open(dir.path()).unwrap();
    assert_eq!(vault::links(raw), ["A|да"]);
    assert_eq!(v.backlinks("A.md").unwrap()[0].count, 1);
    let rows = v.reading("B.md").unwrap();
    assert_eq!(rows.iter().filter(|l| l.task.is_some()).count(), 1);
    assert_eq!(rows[2].text, "[[A]] **пример**");
    assert!(rows[2].code.is_some());
    assert!(rows[2].formats.is_empty());
    assert_eq!(rows.iter().flat_map(|l| &l.spans).count(), 2);
    let plan = v.plan_rename("A.md", "Next.md").unwrap();
    assert_eq!(plan.count(), 1);
    v.apply_rename(plan, vault::LinkPolicy::Once).unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("B.md")).unwrap(),
        raw.replace("[[A|да]]", "[[Next|да]]")
    );
}

#[test]
fn code_blocks_keep_source_rows_indentation_and_literal_copy() {
    let dir = tempfile::tempdir().unwrap();
    let raw = "---\ntitle: Проверка\n---\n# Раздел\n~~~~rust sample\nfn main() {\n    // 🧭 [[A]] #тег\n\n    ~~~\n}\n~~~~\nПосле\n\n    пример\n        пример 2\n\n> ```js\n> - [ ] код\n> ```\n\n~~~\n~~~\n\n```md\n**конец**";
    fs::write(dir.path().join("A.md"), raw).unwrap();
    fs::write(dir.path().join("B.md"), "![[A#Раздел]]").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let page = v.reading("B.md").unwrap();
    let blocks = page
        .iter()
        .filter_map(|l| {
            l.code
                .as_ref()?
                .header
                .as_ref()
                .map(|h| (l.source_row, h.language.as_str(), h.contents.as_ref()))
        })
        .collect::<Vec<_>>();
    assert_eq!(
        blocks,
        [
            (
                5,
                "rust",
                "fn main() {\n    // 🧭 [[A]] #тег\n\n    ~~~\n}\n"
            ),
            (13, "", "пример\n    пример 2\n"),
            (17, "js", "- [ ] код\n"),
            (20, "", ""),
            (24, "md", "**конец**")
        ]
    );
    let code = page.iter().filter(|l| l.code.is_some()).collect::<Vec<_>>();
    assert_eq!(
        code.iter().map(|l| l.source_row).collect::<Vec<_>>(),
        [5, 6, 7, 8, 9, 13, 14, 17, 20, 24]
    );
    assert!(
        code.iter().all(|l| l.depth == 1
            && l.spans.is_empty()
            && l.task.is_none()
            && l.formats.is_empty())
    );
    assert_eq!(
        code.iter()
            .filter(|l| l.code.as_ref().unwrap().last)
            .count(),
        5
    );
    assert_eq!(
        page.iter().find(|l| l.source_row == 11).unwrap().text,
        "После"
    );
    assert_eq!(fs::read_to_string(dir.path().join("A.md")).unwrap(), raw);
}

#[test]
fn reading_large_code_block_limits_rows_without_truncating_copy() {
    let dir = tempfile::tempdir().unwrap();
    let body = "    # 🧭\n".repeat(5100);
    let source = format!("~~~text\n{body}~~~\nПосле");
    fs::write(dir.path().join("A.md"), &source).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let page = v.reading("A.md").unwrap();
    assert_eq!(page.len(), 5001);
    let header = page[0].code.as_ref().unwrap().header.as_ref().unwrap();
    assert_eq!(&*header.contents, body);
    assert_eq!(page[4999].source_row, 5000);
    assert_eq!(page[5000].text, "Продолжение доступно в исходнике");
    assert_eq!(fs::read_to_string(dir.path().join("A.md")).unwrap(), source);
}

#[test]
fn separate_id_targets_code_instead_of_skipping_to_previous_paragraph() {
    let dir = tempfile::tempdir().unwrap();
    let raw = "---\ntitle: Тест\n---\nПредыдущий абзац\n\n~~~md\n^example\n- [ ] [[A]]\n~~~\n\n^example\n\n    точный отступ\n\n^indent\n\nДальше";
    fs::write(dir.path().join("A.md"), raw).unwrap();
    fs::write(dir.path().join("B.md"), "![[A#^example]]\n![[A#^indent]]").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    assert_eq!(vault::fragment_row(raw, "A#^example"), Some(5));
    assert_eq!(vault::fragment_row(raw, "A#^indent"), Some(12));
    let page = v.reading("B.md").unwrap();
    assert_eq!(
        page.iter()
            .filter(|l| l.depth == 1)
            .map(|l| (l.source_row, l.text.as_str()))
            .collect::<Vec<_>>(),
        [(6, "^example"), (7, "- [ ] [[A]]"), (12, "точный отступ")]
    );
    assert!(
        page.iter()
            .filter(|l| l.depth == 1)
            .all(|l| l.code.is_some() && l.task.is_none() && l.spans.is_empty())
    );
    assert_eq!(fs::read_to_string(dir.path().join("A.md")).unwrap(), raw);
}

#[test]
fn nested_callouts_preserve_actions_sources_and_code() {
    let dir = tempfile::tempdir().unwrap();
    let raw = "---\ntitle: Проверка\n---\n> [!IMPORTANT]+ **В путь** [[B|карта]]\n> Билет #поход\n> > [!faq]-\n> > - [ ] взять 🧭\n> > ![[B]]\n> Снова здесь\n> ~~~md\n> [!note] **пример**\n> ~~~\n\n> [!Other-type]\n\n> Цитата\n> [!note] не начало\n\n~~~\n> [!danger] Пример\n~~~";
    let file = dir.path().join("A.md");
    fs::write(&file, raw).unwrap();
    fs::write(dir.path().join("B.md"), "> [!error] Осторожно\n> текст").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let page = v.reading("A.md").unwrap();
    let headers = page
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            l.callout
                .as_ref()
                .map(|h| (i, l.text.as_str(), h.kind, h.fold, l.parent_callout))
        })
        .collect::<Vec<_>>();
    assert_eq!(
        headers,
        [
            (0, "В путь карта", "tip", Some(false), None),
            (2, "Faq", "question", Some(true), Some(0)),
            (5, "Осторожно", "danger", None, Some(2)),
            (10, "Other-type", "note", None, None)
        ]
    );
    assert_eq!(&page[0].text[page[0].spans[0].0.clone()], "карта");
    assert_eq!(&page[1].text[page[1].spans[0].0.clone()], "#поход");
    assert_eq!(page[6].parent_callout, Some(5));
    assert_eq!(page[7].parent_callout, Some(0));
    assert_eq!(page[8].parent_callout, Some(0));
    assert_eq!(page[8].text, "[!note] **пример**");
    assert!(page[8].code.is_some());
    assert_eq!(page.last().unwrap().text, "> [!danger] Пример");
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    let task = page[3].task.as_ref().unwrap();
    assert_eq!(task.row, 6);
    let undo = v.toggle_task(task).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        raw.replace("[ ]", "[x]")
    );
    v.toggle_task(&undo).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
}

#[test]
fn insert_callout_selects_type_preserves_unicode_and_refuses_yaml() {
    let raw = "---\ntitle: Тест\n---\n🪶 Текст\n- [ ] дело\nПосле";
    let start = raw.find('🪶').unwrap();
    let end = raw.find("После").unwrap();
    let (text, kind) = vault::wrap_callout(raw, start..end).unwrap();
    let mut next = raw.to_string();
    next.replace_range(start..end, &text);
    assert_eq!(
        next,
        "---\ntitle: Тест\n---\n> [!note]\n> 🪶 Текст\n> - [ ] дело\nПосле"
    );
    assert_eq!(&next[kind], "note");
    assert!(vault::wrap_callout(raw, 0..end).is_err());
    assert!(vault::wrap_callout(raw, start + 1..end).is_err());
    assert_eq!(
        vault::wrap_callout("", 0..0).unwrap(),
        ("> [!note]\n> ".into(), 4..8)
    );
    let (text, kind) = vault::wrap_callout("а б", 2..2).unwrap();
    assert_eq!(text, "\n> [!note]\n> \n");
    assert_eq!(kind, 7..11);
}

#[test]
fn image_resolution_sizes_isolation_and_source_coordinates() {
    let (d, v) = lab();
    let raw = fs::read(d.path().join("образец.svg")).unwrap();
    let page = v.reading("Обзор.md").unwrap();
    let img = page.iter().find_map(|l| l.picture.as_ref()).unwrap();
    assert_eq!(img.size, Some((64, None)));
    assert_eq!(v.image_bytes(&img.path).unwrap(), raw);
    for f in [
        "Обзор.md",
        "../образец.svg",
        "Доска.canvas",
        "Реестр.base",
        "./образец.svg",
        "https://invalid.example/file.png",
    ] {
        assert!(v.image_bytes(f).is_err());
    }
    fs::create_dir(d.path().join("Медиа")).unwrap();
    fs::write(d.path().join("Медиа/Летний день.png"), [1, 2, 3]).unwrap();
    for dir in ["Архив", "Проекты"] {
        fs::write(d.path().join(dir).join("A.jpg"), [0]).unwrap();
    }
    let source = "> [!info]\n> ![Вид|200x100](../Медиа/Летний%20день.png)\n\n![[A.jpg]]\n![[./A.jpg|125]]\n![[../../образец.svg]]\n![[%2e%2e/%2e%2e/образец.svg]]\n![вне](https://example.org/a.png)\n~~~\n![[образец.svg]]\n~~~";
    fs::write(d.path().join("Проекты/Фото.md"), source).unwrap();
    fs::write(d.path().join("Parent.md"), "![[Проекты/Фото]]").unwrap();
    let v = Vault::open(d.path()).unwrap();
    let page = v.reading("Parent.md").unwrap();
    let images = page
        .iter()
        .filter_map(|l| {
            l.picture.as_ref().map(|p| {
                (
                    l.source_row,
                    l.depth,
                    l.parent_callout,
                    p.path.as_str(),
                    p.size,
                )
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(
        images,
        [
            (
                1,
                1,
                Some(1),
                "Медиа/Летний день.png",
                Some((200, Some(100)))
            ),
            (4, 1, None, "Проекты/A.jpg", Some((125, None)))
        ]
    );
    assert!(page.iter().any(|l| l.text.contains("Уточните путь")));
    assert_eq!(fs::read(d.path().join("образец.svg")).unwrap(), raw);
    assert_eq!(
        fs::read_to_string(d.path().join("Проекты/Фото.md")).unwrap(),
        source
    );
}

#[test]
fn inline_images_keep_text_actions_and_source_positions() {
    use vault::Inline;
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    fs::create_dir(root.join("D")).unwrap();
    fs::write(root.join("D/Фото 1.svg"), "<svg/>").unwrap();
    fs::write(root.join("Parent.md"), "![[D/Child]]").unwrap();
    let raw = "> [!note]- Виды\n> **Слева** ![[./Фото 1.svg|24]] [[Parent|назад]] ![Вид|32x16](<Фото 1.svg> \"Схема\") #город\n\n- [ ] До ![[Фото 1.svg]] *после*\n\n`![[Фото 1.svg]]` \\![[Фото 1.svg]] ![вне](https://example.org/a.svg) ![[нет.png]]";
    fs::write(root.join("D/Child.md"), raw).unwrap();
    let v = Vault::open(root).unwrap();
    let page = v.reading("Parent.md").unwrap();
    let row = &page[2];
    assert_eq!(
        (row.source_row, row.depth, row.parent_callout),
        (1, 1, Some(1))
    );
    assert_eq!(row.text, "Слева \u{fffc} назад \u{fffc} #город");
    let spans = row
        .spans
        .iter()
        .map(|(r, _)| &row.text[r.clone()])
        .collect::<Vec<_>>();
    assert_eq!(spans, ["\u{fffc}", "назад", "\u{fffc}", "#город"]);
    for (i, size) in [(0, (24, None)), (2, (32, Some(16)))] {
        let Inline::Picture(p) = &row.spans[i].1 else {
            panic!()
        };
        assert_eq!(p.path, "D/Фото 1.svg");
        assert_eq!(p.size, Some(size));
    }
    assert!(
        matches!(&row.spans[1].1, Inline::Link{from,target} if from=="D/Child.md" && target=="Parent|назад")
    );
    assert!(matches!(&row.spans[3].1, Inline::Tag(t) if t=="город"));
    let task = page.iter().find(|r| r.task.is_some()).unwrap();
    assert_eq!(task.text, "☐  До \u{fffc} после");
    assert_eq!(&task.text[task.formats[0].0.clone()], "после");
    let last = page.last().unwrap();
    assert!(!last.text.contains('\u{fffc}'));
    assert!(last.text.contains("![[нет.png]]"));
    assert_eq!(fs::read_to_string(root.join("D/Child.md")).unwrap(), raw);
}

#[test]
fn reading_buffer_keeps_draft_tasks_tied_to_exact_revision() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Main.md");
    let raw = "\u{feff}# План\r\n- [ ] первая\r\n![[Child]]";
    fs::write(&path, raw).unwrap();
    fs::write(dir.path().join("Child.md"), "## Пример").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let n = v.read("Main.md").unwrap();
    let draft = n.text.replace("первая", "**другая**");
    let page = v.reading_buffer(n.clone(), draft.clone()).unwrap();
    assert_eq!(page.lines[1].text, "☐  другая");
    assert!(
        page.lines
            .iter()
            .any(|r| r.depth == 1 && r.text == "Пример")
    );
    let task = page.lines[1].task.as_ref().unwrap();
    assert!(v.toggle_task(task).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    let revision = v.save("Main.md", &n.rev, &draft).unwrap();
    assert_eq!(page.root_revision, revision);
    v.toggle_task(task).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        raw.replace("[ ] первая", "[x] **другая**")
    );
    assert!(v.toggle_task(task).is_err());
}

#[test]
fn refreshed_transclusion_keeps_local_revision_and_reports_changed_tags() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("Main.md");
    let child = dir.path().join("Child.md");
    let raw = "\u{feff}- [ ] исходник\r\n![[Child]]\r\n";
    fs::write(&main, raw).unwrap();
    fs::write(&child, "#первый").unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let note = vault.read("Main.md").unwrap();
    let text = note.text.replace("исходник", "локально");
    let original = vault.reading_buffer(note.clone(), text.clone()).unwrap();
    let external = raw.replace("исходник", "извне");
    fs::write(&main, &external).unwrap();
    fs::write(&child, "#второй").unwrap();
    assert!(original.sources.changed(&vault));
    let refreshed = vault
        .reading_buffer_with_sources(note.clone(), text.clone(), Some(&original.sources))
        .unwrap();
    assert_eq!(refreshed.root_revision, original.root_revision);
    assert!(refreshed.lines[0].text.contains("локально"));
    assert!(
        refreshed
            .lines
            .iter()
            .any(|l| l.depth > 0 && l.text.contains("второй"))
    );
    assert_eq!(refreshed.changed_tags.len(), 1);
    assert_eq!(refreshed.changed_tags[0].0, "Child.md");
    assert!(!refreshed.sources.changed(&vault));
    assert!(
        vault
            .toggle_task(refreshed.lines[0].task.as_ref().unwrap())
            .is_err()
    );
    let again = vault
        .reading_buffer_with_sources(note, text, Some(&refreshed.sources))
        .unwrap();
    assert!(again.changed_tags.is_empty());
    assert_eq!(fs::read_to_string(main).unwrap(), external);
    assert_eq!(fs::read_to_string(child).unwrap(), "#второй");
}

#[test]
fn reading_and_live_cards_share_unsaved_nested_fragments_without_writes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let raw = "![[Branch]]";
    let saved = "\u{feff}# Раздел\r\n- [ ] сохранено\r\n";
    fs::write(root.join("Root.md"), raw).unwrap();
    fs::write(root.join("Branch.md"), "нет вставки").unwrap();
    fs::write(root.join("Leaf.md"), saved).unwrap();
    fs::write(root.join("Other.md"), "другое").unwrap();
    let v = Vault::open(root).unwrap();
    let n = v.read("Root.md").unwrap();
    let branch = v.read("Branch.md").unwrap();
    let leaf = v.read("Leaf.md").unwrap();
    let disk = v.reading_page("Root.md", None).unwrap();
    let mut buffers = vault::ReadingBuffers::default();
    buffers.insert(&branch, || "![[Leaf#Раздел]]\n![[Leaf#Раздел]]".into());
    let draft = "# Раздел\n- [ ] черновик #локально\n# Дальше\nне показывать\n";
    buffers.insert(&leaf, move || draft.to_owned());
    buffers.insert(&v.read("Other.md").unwrap(), || panic!("unrelated buffer"));
    assert!(disk.sources.changed_with_buffers(&v, &buffers));
    let page = v
        .reading_with_buffers(n.clone(), raw.into(), Some(&disk.sources), &buffers)
        .unwrap();
    assert!(page.sources.contains("Leaf.md"));
    assert!(!page.sources.contains("Other.md"));
    assert!(page.changed_tags.is_empty());
    assert_eq!(
        page.lines
            .iter()
            .filter(|l| l.text.contains("черновик"))
            .count(),
        2
    );
    assert!(!page.lines.iter().any(|l| l.text.contains("не показывать")));
    assert!(!page.sources.changed_with_buffers(&v, &buffers));
    assert!(page.sources.changed(&v));
    let live = v.live_notes_with_buffers(
        "Root.md",
        raw.into(),
        &[(0, 0..raw.len(), raw.into())],
        &buffers,
    );
    assert_eq!(live.cards.len(), 1);
    let task = live.cards[0]
        .rows
        .iter()
        .find_map(|r| r.task.as_ref())
        .unwrap();
    assert_eq!(task.path, "Leaf.md");
    assert!(v.toggle_task(task).is_err());
    let external = saved.replace("сохранено", "извне");
    fs::write(root.join("Leaf.md"), &external).unwrap();
    assert!(!live.sources.changed_with_buffers(&v, &buffers));
    assert!(v.toggle_task(task).is_err());
    assert_eq!(fs::read_to_string(root.join("Leaf.md")).unwrap(), external);
    assert_eq!(fs::read_to_string(root.join("Root.md")).unwrap(), raw);
    assert_eq!(
        fs::read_to_string(root.join("Branch.md")).unwrap(),
        "нет вставки"
    );
    buffers.insert(&leaf, || "новый текст".into());
    assert!(live.sources.changed_with_buffers(&v, &buffers));
    let reverted = leaf.text.clone();
    buffers.insert(&leaf, move || reverted.clone());
    let clean = v
        .reading_with_buffers(n, raw.into(), Some(&page.sources), &buffers)
        .unwrap();
    assert!(clean.lines.iter().any(|l| l.text.contains("извне")));
    assert_eq!(clean.changed_tags.len(), 1);
    assert_eq!(clean.changed_tags[0].0, "Leaf.md");
}

#[test]
fn w05_base_table_preserves_original_and_quoted_digits() {
    let (d, v) = lab();
    let path = d.path().join("Реестр.base");
    let raw = fs::read(&path).unwrap();
    assert_eq!(raw.len(), 150);
    let mut after = raw.clone();
    after.push(b'\n');
    assert_eq!(after, fs::read(expected().join("Реестр.base")).unwrap());
    assert!(
        v.tree(&Default::default(), 0)
            .contains(&"Реестр.base".into())
    );
    assert_eq!(v.quick("реестр", 0), ["Реестр.base"]);
    assert_eq!(
        v.base_target("Обзор.md", "Реестр.base|Таблица")
            .unwrap()
            .unwrap(),
        "Реестр.base"
    );
    for bytes in [
        raw.clone(),
        after,
        String::from_utf8(raw.clone())
            .unwrap()
            .replace('\n', "\r\n")
            .into_bytes(),
    ] {
        fs::write(&path, &bytes).unwrap();
        let data = v.base("Реестр.base", 0, || false).unwrap();
        assert_eq!(data.views, ["Заметки"]);
        let t = data.table.unwrap();
        assert_eq!(t.headers, ["Имя", "Папка", "custom"]);
        assert_eq!((t.skipped, t.rows.len()), (0, 5));
        assert!(t.rows.iter().any(|r| r.cells == ["Обзор", "/", "007"]));
        for dir in ["Архив", "Проекты"] {
            assert!(t.rows.iter().any(|r| r.cells == ["А", dir, ""]))
        }
        assert_eq!(t.rows.iter().filter(|r| r.cells[2].is_empty()).count(), 4);
        assert!(v.read("Реестр.base").is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn base_position_round_trip_and_definition_guard() {
    let d = tempfile::tempdir().unwrap();
    let source = "filters: 'file.ext == \"md\"'\nviews:\n  - type: table\n    name: First\n    order: [file.name, file.path]\n  - type: table\n    name: Second\n";
    for i in 0..83 {
        fs::write(d.path().join(format!("{i:02}.md")), "").unwrap();
    }
    let v = Vault::open(d.path()).unwrap();
    let read = || v.base_source(source.into(), 0, || false).unwrap();
    let doc = read();
    assert!(doc.table.is_ok(), "{:?}", doc.table.as_ref().err());
    let mut tab: vault::BaseState =
        serde_json::from_str(r#"{"path":"A.base","active":true,"view":0}"#).unwrap();
    assert!(tab.position.is_none());
    assert!(
        serde_json::to_value(&tab)
            .unwrap()
            .get("position")
            .is_none()
    );
    tab.position = doc.position(Some((0, true)), 80, [15, 60]);
    let mut layout = vault::Layouts {
        last: Some(vault::Layout {
            bases: vec![tab.clone()],
            ..Default::default()
        }),
        ..Default::default()
    };
    layout.validate().unwrap();
    let decoded: vault::Layouts =
        serde_json::from_slice(&serde_json::to_vec(&layout).unwrap()).unwrap();
    assert_eq!(decoded, layout);
    let mut next = read();
    let pos = next.restore_position(tab.position.clone()).unwrap();
    assert_eq!((pos.page, pos.scroll), (1, [15, 60]));
    assert_eq!(next.table.unwrap().rows[80].path, "02.md");
    let mut smaller = read();
    smaller.table.as_mut().unwrap().rows.truncate(70);
    let pos = smaller.restore_position(tab.position.clone()).unwrap();
    assert_eq!(
        (pos.page, pos.scroll, pos.sort),
        (0, [0, 0], Some((0, true)))
    );
    for mut other in [
        v.base_source(source.into(), 1, || false).unwrap(),
        v.base_source(
            source.replace("file.name, file.path", "file.path, file.name"),
            0,
            || false,
        )
        .unwrap(),
    ] {
        assert!(other.restore_position(tab.position.clone()).is_none());
    }
    let mut bad = tab.position.clone().unwrap();
    bad.sort = Some((2, false));
    assert!(read().restore_position(Some(bad.clone())).is_none());
    bad.sort = Some((64, false));
    layout.last.as_mut().unwrap().bases[0].position = Some(bad);
    assert!(layout.validate().is_err());
}
#[test]
fn bases_combined_filters_unsupported_view_and_cancellation() {
    let d = tempfile::tempdir().unwrap();
    let yaml = r#"filters:
  and:
    - file.ext == "md"
    - or:
        - file.hasTag("город")
        - file.inFolder("Дела")
properties:
  note.status:
    displayName: Этап
views:
  - type: table
    name: Выбор
    order: [file.path, note.status]
    filters:
      not:
        - status == "готово"
  - type: unsupported
    name: Неизвестный вид
  - type: table
    name: Формула
    order: [formula.cost]
"#;
    fs::write(d.path().join("A.base"), yaml).unwrap();
    fs::create_dir(d.path().join("Дела")).unwrap();
    for (p, s) in [
        ("Дела/B.md", "---\nstatus: готово\n---"),
        ("Дела/C.md", "---\nstatus: новое\n---"),
        ("A.md", "#город/район"),
        ("D.md", "обычная строка"),
    ] {
        fs::write(d.path().join(p), s).unwrap();
    }
    let v = Vault::open(d.path()).unwrap();
    let t = v.base("A.base", 0, || false).unwrap().table.unwrap();
    assert_eq!(t.headers, ["Путь", "Этап"]);
    assert_eq!(t.rows.len(), 2);
    assert_eq!(t.rows[1].cells, ["Дела/C.md", "новое"]);
    for i in [1, 2] {
        let doc = v.base("A.base", i, || false).unwrap();
        assert!(doc.table.is_err());
        assert_eq!(doc.source, yaml);
    }
    assert!(v.base("A.base", 0, || true).unwrap().table.is_err());
    assert!(v.base("../A.base", 0, || false).is_err());
}

#[test]
fn separate_block_marker_after_setext_includes_the_whole_title_only() {
    let source = "---\nid: 007\n---\nПлан\nработ 🧭\n---\n\n^plan\n\nТело\n\n^body";
    assert_eq!(vault::fragment_row(source, "#^plan"), Some(3));
    assert_eq!(vault::fragment_row(source, "#^body"), Some(9));
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), source).unwrap();
    fs::write(dir.path().join("B.md"), "![[A#^plan]]").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let page = v.reading_page("B.md", None).unwrap();
    assert_eq!(
        page.lines
            .iter()
            .filter(|l| l.depth == 1 && l.heading)
            .map(|l| (l.source_row, l.heading_level, l.text.as_str()))
            .collect::<Vec<_>>(),
        [(3, 2, "План"), (4, 2, "работ 🧭")]
    );
    assert!(!page.lines.iter().any(|line| line.text.contains("Тело")));
}

#[test]
fn p2_duplicate_preserves_drafts_and_raw_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let raw = "\u{feff}---\r\nid: 007 # keep\r\n---\r\n末";
    fs::write(dir.path().join("A.md"), raw).unwrap();
    let mut v = Vault::open(dir.path()).unwrap();
    let rev = v.read("A.md").unwrap().rev;
    let mut draft = None;
    v.checkpoint("A.md", "local", &mut draft).unwrap();
    assert!(v.duplicate("A.md", &rev).is_err());
    assert!(v.duplicate_closed_note("A.md").is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    draft.unwrap().clear().unwrap();
    let copy = v.duplicate_closed_note("A.md").unwrap();
    assert_eq!(fs::read(dir.path().join(copy)).unwrap(), raw.as_bytes());
}

#[test]
fn p2_footnotes_keep_original_offsets_and_skip_unresolved_numbers() {
    let src = "Я и 🧭 [^1]\n";
    let at = src.find('🧭').unwrap();
    let ranges = [(0.."Я".len(), true), (at..at + 4, false)];
    for inline in [false, true] {
        let edit = vault::insert_footnote(src, &ranges, inline).unwrap();
        let mut next = src.to_owned();
        next.replace_range(edit.range, &edit.text);
        assert_eq!(edit.selections.len(), 2);
        if inline {
            assert_eq!(next, "^[Я] и ^[🧭] [^1]\n");
            assert!(edit.selections[0].1);
            assert_eq!(&next[edit.selections[1].0.clone()], "🧭");
        } else {
            assert_eq!(next, "Я[^2] и 🧭[^3] [^1]\n\n[^2]: \n[^3]: \n");
            for (r, _) in edit.selections {
                assert!(r.is_empty() && next[..r.start].ends_with(": "));
            }
        }
    }
    assert!(
        vault::insert_footnote("a \u{60}code\u{60}", &[(0..1, false), (4..4, false)], false)
            .is_err()
    );
}

#[test]
fn p2_pdf_occurrences_in_prose_and_cells_preserve_source() {
    let dir = tempfile::tempdir().unwrap();
    let raw = "До ![[p.pdf#page=2]] и ![[p.pdf#page=3]] после\n\n| A |\n| --- |\n| ![[p.pdf#page=4]] |\n\n\u{60}![[p.pdf]]\u{60}\n\n![[p.pdf]]";
    fs::write(dir.path().join("A.md"), raw).unwrap();
    fs::write(dir.path().join("p.pdf"), b"%PDF-1.4\n").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let rows = v.reading("A.md").unwrap();
    let pages: Vec<_> = rows
        .iter()
        .filter_map(|line| line.pdf.as_ref().map(|p| p.page))
        .collect();
    assert_eq!(pages, [2, 3, 4, 1]);
    assert!(
        rows.iter()
            .any(|r| r.text.contains("До") && r.text.contains("после"))
    );
    assert_eq!(fs::read_to_string(dir.path().join("A.md")).unwrap(), raw);
}
