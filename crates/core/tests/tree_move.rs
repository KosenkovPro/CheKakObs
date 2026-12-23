use std::fs;
use vault::{LinkPolicy, Vault};
const RAW: &str = "\u{feff}---\r\nref: '[[A/X]]'\r\n---\r\n[[A/X#hi|test]] ![[A/a.png|20]] ![](A/a.png) \x60[[A/X]]\x60\r\n";
fn sample() -> (tempfile::TempDir, Vault) {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    fs::create_dir_all(r.join("A/sub")).unwrap();
    fs::create_dir(r.join("Z")).unwrap();
    fs::write(r.join("A/a.png"), [0, 255, 1]).unwrap();
    fs::write(r.join("A/X.md"), "[home](../Home.md) ![](a.png)").unwrap();
    fs::write(r.join("Home.md"), RAW).unwrap();
    let v = Vault::open(r).unwrap();
    (d, v)
}
#[test]
fn folder_links_roundtrip() {
    let (d, mut v) = sample();
    let p = v.plan_rename("A/", "Z/B").unwrap();
    assert_eq!(p.count(), 4, "{:?}", p.details());
    v.apply_rename(p, LinkPolicy::Once).unwrap();
    assert!(d.path().join("Z/B/sub").is_dir());
    assert_eq!(
        v.read("Z/B/X.md").unwrap().text,
        "[home](../../Home.md) ![](a.png)"
    );
    assert_eq!(
        fs::read_to_string(d.path().join("Home.md")).unwrap(),
        RAW.replace("A/X#", "Z/B/X#")
            .replace("A/a.png", "Z/B/a.png")
    );
    let mut v = Vault::open(d.path()).unwrap();
    v.undo_rename().unwrap();
    assert_eq!(fs::read_to_string(d.path().join("Home.md")).unwrap(), RAW);
    assert_eq!(
        v.read("A/X.md").unwrap().text,
        "[home](../Home.md) ![](a.png)"
    );
}
#[test]
fn attachment_links_roundtrip() {
    let (d, mut v) = sample();
    let p = v.plan_rename("A/a.png", "Z/new pic.png").unwrap();
    assert_eq!(p.count(), 3, "{:?}", p.details());
    v.apply_rename(p, LinkPolicy::Once).unwrap();
    assert_eq!(
        fs::read(d.path().join("Z/new pic.png")).unwrap(),
        [0, 255, 1]
    );
    assert!(
        v.read("A/X.md")
            .unwrap()
            .text
            .contains("../Z/new%20pic.png")
    );
    v.undo_rename().unwrap();
    let p = v.plan_rename("A/a.png", "Z/new.png").unwrap();
    v.apply_rename(p, LinkPolicy::Skip).unwrap();
    assert_eq!(fs::read_to_string(d.path().join("Home.md")).unwrap(), RAW);
    v.undo_rename().unwrap();
}
#[test]
fn external_changes_and_stale_plan() {
    let (d, mut v) = sample();
    let r = d.path();
    let p = v.plan_rename("A/", "B").unwrap();
    fs::write(r.join("A/a.png"), "changed").unwrap();
    assert!(v.apply_rename(p, LinkPolicy::Once).is_err());
    let p = v.plan_rename("A/", "B").unwrap();
    v.apply_rename(p, LinkPolicy::Once).unwrap();
    let file = r.join("B/a.png");
    fs::write(&file, "external").unwrap();
    assert!(v.undo_rename().is_err());
    assert_eq!(fs::read(&file).unwrap(), b"external");
    fs::write(&file, "changed").unwrap();
    fs::write(r.join("Home.md"), "second").unwrap();
    assert!(v.undo_rename().is_err());
    assert!(file.exists());
}
#[test]
fn invalid_targets_and_unsupported_children() {
    let (d, v) = sample();
    for to in ["Z", "A/sub/nested", ".hidden", "../out", "Z//", "Z/.bad"] {
        assert!(v.plan_rename("A/", to).is_err(), "{to}")
    }
    assert!(v.plan_rename("A/a.png", "A/new.jpg").is_err());
    for name in [".private", "doc.base", "board.canvas", "unknown.bin"] {
        let file = d.path().join("A").join(name);
        fs::write(&file, "{}").unwrap();
        assert!(
            Vault::open(d.path())
                .unwrap()
                .plan_rename("A/", "B")
                .is_err()
        );
        fs::remove_file(file).unwrap();
    }
}
#[test]
fn nested_bookmarks_and_siblings() {
    use vault::{Bookmark, Workspace};
    let mut ws = Workspace::default();
    ws.bookmarks.extend(["A/X.md".into(), "A2/X.md".into()]);
    ws.targets.extend([
        Bookmark::Folder("A/".into()),
        Bookmark::Folder("A/sub/".into()),
        Bookmark::block("A/X.md", "line ^x", 0).unwrap(),
    ]);
    let before = ws.clone();
    assert!(ws.relocate_bookmarks("A/", "Z/B/"));
    assert!(ws.bookmarks.contains("A2/X.md"));
    assert!(ws.bookmarks.contains("Z/B/X.md"));
    assert!(ws.targets.contains(&Bookmark::Folder("Z/B/".into())));
    assert!(ws.targets.contains(&Bookmark::Folder("Z/B/sub/".into())));
    assert!(
        ws.targets
            .contains(&Bookmark::block("Z/B/X.md", "line ^x", 0).unwrap())
    );
    assert!(ws.relocate_bookmarks("Z/B/", "A/"));
    assert_eq!(ws, before);
}
#[test]
fn empty_folder_and_destination_collision() {
    let (d, mut v) = sample();
    let p = v.plan_rename("A/sub/", "Empty").unwrap();
    assert_eq!(p.count(), 0);
    fs::create_dir(d.path().join("Empty")).unwrap();
    assert!(v.apply_rename(p, LinkPolicy::Once).is_err());
    assert!(d.path().join("A/sub").exists());
    let p = v.plan_rename("A/sub/", "Other").unwrap();
    v.apply_rename(p, LinkPolicy::Once).unwrap();
    assert!(d.path().join("Other").is_dir());
    v.undo_rename().unwrap();
    assert!(d.path().join("A/sub").is_dir());
}
#[test]
fn preview_checks_the_revision_observed_on_open() {
    let (d, v) = sample();
    for (from, to) in [("A/", "B"), ("A/a.png", "b.png")] {
        let file = d.path().join("A/a.png");
        let revision = v.entry_revision(from).unwrap();
        assert!(v.plan_entry_rename(from, to, &revision).is_ok());
        fs::write(&file, [0, 254, 1]).unwrap();
        assert!(v.plan_entry_rename(from, to, &revision).is_err());
        assert!(!d.path().join(to).exists());
        fs::write(file, [0, 255, 1]).unwrap();
    }
}
#[test]
fn startup_only_opens_tab_documents_even_beyond_first_tree_page() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    let mut ws = vault::Workspace::default();
    let first = |ws: &vault::Workspace| {
        Vault::open(r)
            .unwrap()
            .startup_document(ws)
            .map(str::to_owned)
    };
    for name in ["A.svg", "B.wav", "C.webm", "D.mp3"] {
        fs::write(r.join(name), []).unwrap()
    }
    assert_eq!(first(&ws), None);
    fs::write(r.join("Z.pdf"), []).unwrap();
    assert_eq!(first(&ws).as_deref(), Some("Z.pdf"));
    fs::write(r.join("E.canvas"), "{}").unwrap();
    fs::write(r.join("F.base"), "").unwrap();
    ws.canvas = true;
    ws.bases = true;
    assert_eq!(first(&ws).as_deref(), Some("E.canvas"));
    ws.canvas = false;
    assert_eq!(first(&ws).as_deref(), Some("F.base"));
    ws.bases = false;
    assert_eq!(first(&ws).as_deref(), Some("Z.pdf"));
    for i in 0..201 {
        fs::create_dir(r.join(i.to_string())).unwrap();
    }
    fs::write(r.join("Last.md"), "body").unwrap();
    assert_eq!(first(&ws).as_deref(), Some("Last.md"));
}
#[test]
fn queued_note_plan_rejects_replaced_source_and_new_edits() {
    let (d, mut v) = sample();
    let note = v.read("A/X.md").unwrap();
    let p = v.plan_note_rename("A/X.md", "A/Y.md", &note.rev).unwrap();
    let source = d.path().join("A/X.md");
    fs::write(&source, "external").unwrap();
    assert!(v.plan_note_rename("A/X.md", "A/Y.md", &note.rev).is_err());
    assert!(v.apply_rename(p, LinkPolicy::Once).is_err());
    assert_eq!(fs::read_to_string(source).unwrap(), "external");
    assert!(!d.path().join("A/Y.md").exists());
    assert_eq!(fs::read_to_string(d.path().join("Home.md")).unwrap(), RAW);
}
