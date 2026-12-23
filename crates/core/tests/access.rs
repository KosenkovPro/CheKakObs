#![cfg(windows)]
use std::{fs, path::Path, process::Command};
use vault::{LinkPolicy, Vault};

const NAME: &str = "Проверка.md";
const BASE: &str = "\u{feff}---\r\nid: 007\r\n---\r\nИсходник 🧭\r\n";
const EDIT: &str = "---\nid: 007\n---\nПравка 🧭\n";

// Only ever pass paths within a newly created disposable vault.
fn acl(file: &Path, args: &[&str]) {
    let result = Command::new("icacls.exe")
        .arg(file)
        .args(args)
        .output()
        .unwrap();
    assert!(result.status.success(), "icacls failed: {result:?}");
}

#[test]
fn denied_write_keeps_original_and_recoverable_draft() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(NAME);
    fs::write(&path, BASE).unwrap();
    let mut vault = Vault::open(root.path()).unwrap();
    let note = vault.read(NAME).unwrap();
    let edit = note.encoded(EDIT).unwrap();
    let mut slot = None;
    vault.checkpoint(NAME, &edit, &mut slot).unwrap();
    acl(&path, &["/deny", "*S-1-1-0:(WD)"]);
    assert!(!path.metadata().unwrap().permissions().readonly());
    assert_eq!(
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::PermissionDenied
    );
    let error = vault.save(NAME, &note.rev, EDIT).unwrap_err();
    assert!(error.contains("запис"), "{error}");
    let plan = vault.plan_rename(NAME, "Новая.md").unwrap();
    assert!(vault.apply_rename(plan, LinkPolicy::Once).is_err());
    assert!(vault.trash(NAME, &note.rev).is_err());
    assert_eq!(root.path().read_dir().unwrap().count(), 1);
    assert_eq!(fs::read(&path).unwrap(), BASE.as_bytes());
    let v = Vault::open(root.path()).unwrap();
    assert!(!v.pending_rename().unwrap());
    let drafts = v.drafts().unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(v.snapshot_text(NAME, &drafts[0]).unwrap(), EDIT);
    acl(&path, &["/reset"]);
    v.save(NAME, &note.rev, EDIT).unwrap();
    assert_eq!(fs::read(&path).unwrap(), edit.as_bytes());
    slot.unwrap().clear().unwrap();
    assert!(v.drafts().unwrap().is_empty());
}

#[test]
fn protected_acl_is_not_silently_replaced() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(NAME);
    fs::write(&path, BASE).unwrap();
    acl(&path, &["/inheritance:d"]);
    fs::File::options().write(true).open(&path).unwrap();
    let mut v = Vault::open(root.path()).unwrap();
    let rev = v.read(NAME).unwrap().rev;
    assert!(v.save(NAME, &rev, EDIT).unwrap_err().contains("ACL"));
    let plan = v.plan_rename(NAME, "Другая.md").unwrap();
    assert!(v.apply_rename(plan, LinkPolicy::Skip).is_err());
    assert_eq!(fs::read(&path).unwrap(), BASE.as_bytes());
    assert_eq!(root.path().read_dir().unwrap().count(), 1);
    assert!(!v.pending_rename().unwrap());
    acl(&path, &["/reset"]);
    v.save(NAME, &rev, EDIT).unwrap();
}

#[test]
fn acl_on_link_prevents_partial_rename_and_preserves_previous_undo() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(NAME);
    let link = root.path().join("Индекс.md");
    fs::write(&path, BASE).unwrap();
    fs::write(&link, "[[Проверка]]").unwrap();
    fs::write(root.path().join("Start.md"), "test").unwrap();
    let mut v = Vault::open(root.path()).unwrap();
    let first = v.plan_rename("Start.md", "End.md").unwrap();
    v.apply_rename(first, LinkPolicy::Once).unwrap();
    let plan = v.plan_rename(NAME, "Новая.md").unwrap();
    acl(&link, &["/inheritance:d"]);
    assert!(
        v.apply_rename(plan, LinkPolicy::Once)
            .unwrap_err()
            .contains("ACL")
    );
    assert_eq!(fs::read(&path).unwrap(), BASE.as_bytes());
    assert_eq!(fs::read_to_string(&link).unwrap(), "[[Проверка]]");
    assert!(!root.path().join("Новая.md").exists());
    v.undo_rename().unwrap();
    assert!(root.path().join("Start.md").exists());
    acl(&link, &["/reset"]);
}
