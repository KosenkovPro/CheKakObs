use std::fs;
use vault::{JournalCreation, Vault, VaultReader};

fn fixture() -> (tempfile::TempDir, VaultReader) {
    let dir = tempfile::Builder::new()
        .prefix("ckobs-journal")
        .tempdir()
        .unwrap();
    let root = dir.path();
    fs::create_dir(root.join("Inbox")).unwrap();
    fs::write(
        root.join("Template.md"),
        "\u{feff}# {{title}}\r\n{{date}}\r\n",
    )
    .unwrap();
    let v = Vault::open(root).unwrap();
    let old = v.workspace().unwrap();
    let mut ws = old.clone();
    ws.journal.unique = true;
    ws.journal.unique_folder = "Inbox".into();
    ws.journal.unique_template = "Template.md".into();
    ws.journal.random = true;
    ws.journal.excluded = "A/skip".into();
    v.save_workspace(&old, &ws).unwrap();
    let reader = VaultReader::open(root).unwrap();
    (dir, reader)
}

#[test]
fn unique_uses_reviewed_bytes_and_refuses_a_new_target() {
    let (dir, reader) = fixture();
    let plan = JournalCreation::prepare_unique(&reader, None).unwrap();
    let (path, _, content, token) = plan.preview();
    let dest = dir.path().join(path);
    assert!(!dest.exists());
    let title = dest.file_stem().unwrap().to_str().unwrap();
    assert!(content.starts_with(&format!("\u{feff}# {title}\r\n")));
    let next = JournalCreation::prepare_unique(&reader, Some(token)).unwrap();
    next.commit(token).unwrap();
    assert_eq!(fs::read_to_string(&dest).unwrap(), content);
    let collision = JournalCreation::prepare_unique(&reader, Some(token)).unwrap();
    assert_ne!(collision.preview().0, path);
    let other = dir.path().join(collision.preview().0);
    assert!(collision.commit(token).is_err());
    assert!(!other.exists());
    assert_eq!(fs::read_to_string(dest).unwrap(), content);
}

#[test]
fn unique_checks_template_again_before_writing() {
    let (dir, reader) = fixture();
    let plan = JournalCreation::prepare_unique(&reader, None).unwrap();
    let dest = dir.path().join(plan.preview().0);
    let token = plan.preview().3.to_owned();
    fs::write(dir.path().join("Template.md"), "changed").unwrap();
    assert!(plan.commit(&token).is_err());
    assert!(!dest.exists());
}

#[test]
fn random_read_respects_exact_folder_exclusions_and_encoding() {
    let (dir, mut reader) = fixture();
    let root = dir.path();
    fs::create_dir_all(root.join("A/skip")).unwrap();
    fs::create_dir(root.join("AA")).unwrap();
    for path in ["A/skip/no.md", "AA/no.md", "A/yes.md"] {
        fs::write(root.join(path), "body\r\n").unwrap();
    }
    fs::write(root.join("A/bad.md"), [0xff]).unwrap();
    assert_eq!(
        reader.random_read("A/").unwrap(),
        ("A/yes.md".into(), "body\n".into())
    );
    assert!(reader.random_path("A/skip").is_err());
    let v = Vault::open(root).unwrap();
    let old = v.workspace().unwrap();
    let mut ws = old.clone();
    ws.journal.random = false;
    v.save_workspace(&old, &ws).unwrap();
    assert!(reader.random_path("A").is_err());
}
