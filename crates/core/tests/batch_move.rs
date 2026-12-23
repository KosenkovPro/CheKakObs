use std::{collections::BTreeSet, fs};
use vault::{LinkPolicy, Vault};
const INDEX: &str = "\u{feff}---\r\nkey: '[[A/One]]'\r\n---\r\n[[A/One#top|first]] [two](B/Two.md) ![[A/icon.svg|30]]\r\n";
const ONE: &str = "[next](../B/Two.md) ![](icon.svg) [home](../Index.md)";
const TWO: &str = "[[A/One]] ![](../A/icon.svg)";
fn sample() -> (tempfile::TempDir, Vault, BTreeSet<String>) {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    for dir in ["A", "B", "Archive/New"] {
        fs::create_dir_all(r.join(dir)).unwrap();
    }
    fs::write(r.join("Index.md"), INDEX).unwrap();
    fs::write(r.join("A/One.md"), ONE).unwrap();
    fs::write(r.join("A/icon.svg"), [0, 1, 255]).unwrap();
    fs::write(r.join("B/Two.md"), TWO).unwrap();
    let files = ["A/One.md", "A/icon.svg", "B/Two.md"]
        .into_iter()
        .map(String::from)
        .collect();
    let v = Vault::open(r).unwrap();
    (d, v, files)
}
#[test]
fn shared_plan_roundtrip() {
    let (d, mut v, files) = sample();
    let p = v.plan_move_files(&files, "Archive/New/").unwrap();
    assert_eq!(p.moves().len(), 3);
    assert_eq!(p.count(), 7, "{:?}", p.details());
    v.apply_rename(p, LinkPolicy::Once).unwrap();
    assert_eq!(
        v.read("Archive/New/One.md").unwrap().text,
        "[next](Two.md) ![](icon.svg) [home](../../Index.md)"
    );
    assert_eq!(
        v.read("Archive/New/Two.md").unwrap().text,
        "[[Archive/New/One]] ![](icon.svg)"
    );
    let r = d.path();
    assert_eq!(
        fs::read_to_string(r.join("Index.md")).unwrap(),
        INDEX
            .replace("A/One#", "Archive/New/One#")
            .replace("B/Two", "Archive/New/Two")
            .replace("A/icon", "Archive/New/icon")
    );
    let mut v = Vault::open(r).unwrap();
    assert_eq!(v.undo_moves().unwrap().len(), 3);
    assert_eq!(fs::read_to_string(r.join("Index.md")).unwrap(), INDEX);
    assert_eq!(v.read("A/One.md").unwrap().text, ONE);
    assert_eq!(v.read("B/Two.md").unwrap().text, TWO);
    assert_eq!(fs::read(r.join("A/icon.svg")).unwrap(), [0, 1, 255]);
    assert!(r.join("Archive/New").read_dir().unwrap().next().is_none());
}
#[test]
fn stale_member_rejects_all_and_keeps_last_undo() {
    let (d, mut v, files) = sample();
    let p = v.plan_rename("Archive/New/", "Old").unwrap();
    v.apply_rename(p, LinkPolicy::Once).unwrap();
    let p = v.plan_move_files(&files, "Old/").unwrap();
    fs::write(d.path().join("A/icon.svg"), [0, 1, 254]).unwrap();
    assert!(v.apply_rename(p, LinkPolicy::Once).is_err());
    assert!(files.iter().all(|p| d.path().join(p).exists()));
    assert_eq!(
        fs::read_to_string(d.path().join("Index.md")).unwrap(),
        INDEX
    );
    v.undo_moves().unwrap();
    assert!(d.path().join("Archive/New").is_dir());
}
#[test]
fn conflict_blocks_entire_undo() {
    let (d, mut v, files) = sample();
    let p = v.plan_move_files(&files, "").unwrap();
    v.apply_rename(p, LinkPolicy::Skip).unwrap();
    let r = d.path();
    assert_eq!(fs::read_to_string(r.join("Index.md")).unwrap(), INDEX);
    fs::write(r.join("Two.md"), "edited").unwrap();
    assert!(v.undo_moves().is_err());
    assert!(files.iter().all(|p| !r.join(p).exists()));
    assert_eq!(v.read("Two.md").unwrap().text, "edited");
    fs::write(r.join("Two.md"), TWO).unwrap();
    v.undo_moves().unwrap();
    assert!(files.iter().all(|p| r.join(p).exists()));
}
#[test]
fn duplicate_names_and_unsupported_members() {
    let (d, _, files) = sample();
    let r = d.path();
    for path in [
        "B/ONE.md",
        "B/icon.svg",
        "B/Graph.canvas",
        "B/List.base",
        "B/private.txt",
        "Archive/New/Two.md",
    ] {
        fs::write(r.join(path), "{}").unwrap();
    }
    let v = Vault::open(r).unwrap();
    for path in [
        "B/ONE.md",
        "B/icon.svg",
        "B/Graph.canvas",
        "B/List.base",
        "B/private.txt",
        "B/",
        "../x.md",
    ] {
        let mut group = files.clone();
        group.insert(path.into());
        assert!(v.plan_move_files(&group, "").is_err(), "{path}");
    }
    assert!(v.plan_move_files(&files, "Archive/New/").is_err());
    assert!(v.plan_move_files(&files, "A/").is_err());
    assert!(v.plan_move_files(&files, "missing/").is_err());
    assert!(files.iter().all(|p| r.join(p).exists()));
}

#[test]
fn short_markdown_paths_follow_moves_even_when_wikilinks_still_resolve() {
    for batch in [false, true] {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir(r.join("Dest")).unwrap();
        fs::write(r.join("A.md"), "[home](C.md)").unwrap();
        fs::write(r.join("B.svg"), "image").unwrap();
        fs::write(r.join("C.md"), "[[A]] [A](A.md) ![](B.svg)").unwrap();
        let mut v = Vault::open(r).unwrap();
        let files = if batch {
            BTreeSet::from(["A.md".into(), "B.svg".into()])
        } else {
            BTreeSet::from(["A.md".into()])
        };
        let p = v.plan_move_files(&files, "Dest/").unwrap();
        assert_eq!(p.count(), if batch { 3 } else { 2 }, "{:?}", p.details());
        v.apply_rename(p, LinkPolicy::Once).unwrap();
        assert_eq!(v.read("Dest/A.md").unwrap().text, "[home](../C.md)");
        assert_eq!(
            v.read("C.md").unwrap().text,
            if batch {
                "[[A]] [A](Dest/A.md) ![](Dest/B.svg)"
            } else {
                "[[A]] [A](Dest/A.md) ![](B.svg)"
            }
        );
    }
}
