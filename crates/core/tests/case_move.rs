use std::{fs, path::Path};
use vault::{LinkPolicy, Vault};
fn exact(dir: &Path, name: &str) -> bool {
    fs::read_dir(dir)
        .unwrap()
        .any(|e| e.unwrap().file_name() == name)
}
#[test]
fn case_only_note_self_links_and_reopen() {
    let lab = tempfile::tempdir().unwrap();
    let r = lab.path();
    let body = "\u{feff}---\r\nkey: '[[Ёж]]'\r\n---\r\n[[Ёж#Глава|я]]\r\n";
    fs::write(r.join("Ёж.md"), body).unwrap();
    fs::write(r.join("Index.md"), "[[Ёж]] [a](Ёж.md)").unwrap();
    let mut v = Vault::open(r).unwrap();
    let n = v.read("Ёж.md").unwrap();
    let plan = v.plan_note_rename("Ёж.md", "ёж.md", &n.rev).unwrap();
    assert_eq!(plan.count(), 3);
    v.apply_rename(plan, LinkPolicy::Once).unwrap();
    assert!(exact(r, "ёж.md") && !exact(r, "Ёж.md"));
    assert_eq!(
        fs::read_to_string(r.join("ёж.md")).unwrap(),
        body.replace("Ёж#", "ёж#")
    );
    assert_eq!(v.read("Index.md").unwrap().text, "[[ёж]] [a](ёж.md)");
    let mut v = Vault::open(r).unwrap();
    v.undo_rename().unwrap();
    assert!(exact(r, "Ёж.md") && !exact(r, "ёж.md"));
    assert_eq!(fs::read_to_string(r.join("Ёж.md")).unwrap(), body);
    assert_eq!(v.read("Index.md").unwrap().text, "[[Ёж]] [a](Ёж.md)");
}
#[test]
fn case_only_folder_and_attachment() {
    let lab = tempfile::tempdir().unwrap();
    let r = lab.path();
    fs::create_dir_all(r.join("Data/Sub")).unwrap();
    fs::write(r.join("Data/Icon.PNG"), [0, 255, 1]).unwrap();
    fs::write(r.join("Data/Sub/One.md"), "![](../Icon.PNG)").unwrap();
    let body = "[[Data/Sub/One]] ![[Data/Icon.PNG|100]]";
    fs::write(r.join("Index.md"), body).unwrap();
    let mut v = Vault::open(r).unwrap();
    for (from, to) in [("Data/", "DATA/"), ("Data/Icon.PNG", "Data/icon.png")] {
        let rev = v.entry_revision(from).unwrap();
        let p = v.plan_entry_rename(from, to, &rev).unwrap();
        v.apply_rename(p, LinkPolicy::Once).unwrap();
        assert_eq!(v.read("Index.md").unwrap().text, body.replace(from, to));
        assert!(v.movable_entry(to) && !v.movable_entry(from));
        if from.ends_with('/') {
            assert!(exact(r, "DATA") && !exact(r, "Data"));
            assert!(v.contains_note("DATA/Sub/One.md"));
        } else {
            assert!(exact(&r.join("Data"), "icon.png"));
            assert_eq!(v.read("Data/Sub/One.md").unwrap().text, "![](../icon.png)");
        }
        v = Vault::open(r).unwrap();
        v.undo_rename().unwrap();
        assert!(exact(r, "Data") && exact(&r.join("Data"), "Icon.PNG"));
        assert_eq!(fs::read(r.join("Data/Icon.PNG")).unwrap(), [0, 255, 1]);
        assert_eq!(v.read("Index.md").unwrap().text, body);
    }
}
#[test]
fn case_only_extension_preserves_resolution() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    fs::write(r.join("A.md"), "text").unwrap();
    fs::write(r.join("Index.md"), "[[A]]").unwrap();
    let mut v = Vault::open(r).unwrap();
    let p = v.plan_rename("A.md", "A.MD").unwrap();
    v.apply_rename(p, LinkPolicy::Once).unwrap();
    assert_eq!(v.read("Index.md").unwrap().text, "[[A.MD]]");
    v.undo_rename().unwrap();
    assert_eq!(v.read("Index.md").unwrap().text, "[[A]]");
}
#[test]
fn case_only_conflicts_and_skip() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    fs::write(r.join("Name.md"), "old").unwrap();
    fs::write(r.join("Index.md"), "[[Name]]").unwrap();
    let mut v = Vault::open(r).unwrap();
    assert!(v.plan_rename("Name.md", "Name.md").is_err());
    if !r.join("name.md").exists() {
        fs::hard_link(r.join("Name.md"), r.join("name.md")).unwrap();
        assert!(v.plan_rename("Name.md", "name.md").is_err());
        fs::remove_file(r.join("name.md")).unwrap();
    }
    let p = v.plan_rename("Name.md", "name.md").unwrap();
    v.apply_rename(p, LinkPolicy::Skip).unwrap();
    assert_eq!(v.read("Index.md").unwrap().text, "[[Name]]");
    fs::write(r.join("name.md"), "changed").unwrap();
    assert!(v.undo_rename().is_err());
    assert_eq!(v.read("name.md").unwrap().text, "changed");
}
#[test]
fn third_spelling_blocks_undo_without_touching_links() {
    let lab = tempfile::tempdir().unwrap();
    let r = lab.path();
    fs::write(r.join("Test.md"), "body").unwrap();
    fs::write(r.join("Index.md"), "[[Test]]").unwrap();
    let mut v = Vault::open(r).unwrap();
    let p = v.plan_rename("Test.md", "TEST.md").unwrap();
    v.apply_rename(p, LinkPolicy::Once).unwrap();
    fs::rename(r.join("TEST.md"), r.join("temporary.md")).unwrap();
    fs::rename(r.join("temporary.md"), r.join("test.md")).unwrap();
    let mut v = Vault::open(r).unwrap();
    assert!(v.undo_rename().is_err());
    assert!(exact(r, "test.md"));
    assert_eq!(v.read("test.md").unwrap().text, "body");
    assert_eq!(v.read("Index.md").unwrap().text, "[[TEST]]");
}
