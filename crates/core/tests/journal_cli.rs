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

#[test]
fn template_names_titles_and_reviewed_note_creation() {
    let (dir, mut reader) = fixture();
    let root = dir.path();
    fs::create_dir_all(root.join("Templates/Sub")).unwrap();
    let template = "Templates/План.md";
    let raw = "\u{feff}---\r\nkey: '07'\r\n---\r\n# {{title}}\r\n";
    fs::write(root.join(template), raw).unwrap();
    let v = Vault::open(root).unwrap();
    let old = v.workspace().unwrap();
    let mut ws = old.clone();
    ws.journal.library = "Templates".into();
    ws.journal.templates = true;
    v.save_workspace(&old, &ws).unwrap();
    assert_eq!(reader.resolve_template("план").unwrap(), template);
    assert!(reader.resolve_template("Template").is_err());
    let resolved = reader.template_resolved(template, "A/B 1.2").unwrap();
    assert!(resolved.ends_with("# A/B 1.2\n"));
    assert!(
        reader
            .template_content(template, None)
            .unwrap()
            .contains("{{title}}")
    );
    fs::write(root.join("Templates/Sub/План.md"), raw).unwrap();
    assert!(reader.resolve_template("План.md").is_err());
    assert_eq!(reader.resolve_template("Templates/План").unwrap(), template);
    let path = "Inbox/New/Май.md";
    let plan = JournalCreation::prepare_template(&reader, path, template, None).unwrap();
    let token = plan.preview().3.to_owned();
    assert!(!root.join("Inbox/New").exists());
    let changed =
        JournalCreation::prepare_template(&reader, path, "Templates/Sub/План.md", Some(&token))
            .unwrap();
    assert!(changed.commit(&token).is_err());
    assert!(!root.join(path).exists());
    let confirmed =
        JournalCreation::prepare_template(&reader, path, template, Some(&token)).unwrap();
    confirmed.commit(&token).unwrap();
    assert_eq!(
        fs::read_to_string(root.join(path)).unwrap(),
        raw.replace("{{title}}", "Май")
    );
    assert!(JournalCreation::prepare_template(&reader, path, template, None).is_err());
    assert!(JournalCreation::prepare_template(&reader, "other.md", "Template.md", None).is_err());
    let stale = JournalCreation::prepare_template(&reader, "other.md", template, None).unwrap();
    let token = stale.preview().3.to_owned();
    fs::write(root.join(template), "changed").unwrap();
    assert!(stale.commit(&token).is_err());
    assert!(!root.join("other.md").exists());
}

#[test]
fn unique_suffix_participates_in_the_title_and_review() {
    let (dir, reader) = fixture();
    let prepare = |name: &str, content: &str, token: Option<&str>| {
        JournalCreation::prepare_unique_with(&reader, name, content, token)
    };
    assert!(prepare("../План", "body", None).is_err());
    let plan = prepare("План", "A\nB", None).unwrap();
    let (path, _, text, token) = plan.preview();
    assert!(path.ends_with(" План.md"));
    assert!(text.contains(" План\r\n"));
    assert!(text.ends_with("\r\nA\r\nB"));
    assert!(
        prepare("План", "changed", Some(token))
            .unwrap()
            .commit(token)
            .is_err()
    );
    assert!(!dir.path().join(path).exists());
    prepare("План", "A\nB", Some(token))
        .unwrap()
        .commit(token)
        .unwrap();
    assert_eq!(fs::read_to_string(dir.path().join(path)).unwrap(), text);
}

#[test]
fn first_daily_edit_creates_one_reviewed_file_from_template() {
    let (dir, mut reader) = fixture();
    let root = dir.path();
    fs::write(
        root.join("Daily.md"),
        "\u{feff}---\r\nkey: '07'\r\n---\r\n# План\r\nA\r\n# Итоги\r\n",
    )
    .unwrap();
    let v = Vault::open(root).unwrap();
    let old = v.workspace().unwrap();
    let mut ws = old.clone();
    ws.journal.daily = true;
    ws.journal.template = "Daily.md".into();
    ws.journal.folder = "Inbox".into();
    v.save_workspace(&old, &ws).unwrap();
    let date = Some("2026-03-19");
    assert_eq!(reader.existing_daily(date).unwrap(), None);
    let prepare = |heading: &str, token: Option<&str>| {
        JournalCreation::prepare_daily_edit(
            &reader,
            date,
            false,
            "B",
            Some(heading),
            "inline",
            token,
        )
    };
    assert!(prepare("missing", None).is_err());
    let plan = prepare("План", None).unwrap();
    let (path, _, text, token) = plan.preview();
    assert!(!root.join(path).exists());
    assert_eq!(
        text,
        "\u{feff}---\r\nkey: '07'\r\n---\r\n# План\r\nAB\r\n# Итоги\r\n"
    );
    assert!(
        JournalCreation::prepare(&reader, date, Some(token))
            .unwrap()
            .commit(token)
            .is_err()
    );
    prepare("План", Some(token)).unwrap().commit(token).unwrap();
    assert_eq!(reader.existing_daily(date).unwrap().as_deref(), Some(path));
    assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text);
}

#[test]
fn overwrite_reviews_only_body_and_requires_same_target_revision() {
    let (dir, mut reader) = fixture();
    let root = dir.path();
    let path = "Inbox/A.md";
    let dest = root.join(path);
    let prepare =
        |content: &str| vault::NoteCapture::prepare(root, "overwrite", path, content, None, None);
    assert!(!reader.existing_note_target(path).unwrap());
    let create = vault::NoteCapture::prepare(root, "create", path, "new\n", None, None).unwrap();
    let header = "\u{feff}---\r\nkey: '07'\r\n---\r\n";
    fs::write(&dest, format!("{header}old\r\n")).unwrap();
    assert!(reader.existing_note_target(path).unwrap());
    assert!(prepare("new\n").unwrap().commit(create.token()).is_err());
    assert!(prepare("---\nkey: changed\n---\nnew\n").is_err());
    assert!(prepare("").is_err());
    let change = prepare("new\n").unwrap();
    assert_eq!(change.plan().replaced_body(), Some("old\n"));
    let token = change.token().to_owned();
    fs::write(&dest, format!("{header}edited\r\n")).unwrap();
    assert!(change.commit(&token).is_err());
    assert_eq!(
        fs::read_to_string(&dest).unwrap(),
        format!("{header}edited\r\n")
    );
    let update = prepare("---\nkey: '07'\n---\nnew\n").unwrap();
    let token = update.token().to_owned();
    update.commit(&token).unwrap();
    assert_eq!(
        fs::read_to_string(&dest).unwrap(),
        format!("{header}new\r\n")
    );
    fs::write(&dest, "---\nkey: broken\n").unwrap();
    assert!(prepare("new").is_err());
}

#[test]
fn template_overwrite_pins_the_reviewed_template() {
    let (dir, _) = fixture();
    let root = dir.path();
    fs::create_dir(root.join("Templates")).unwrap();
    let source = "Templates/Example.md";
    let target = "Inbox/A.md";
    fs::write(root.join(source), "\u{feff}# {{title}}\r\n").unwrap();
    fs::write(root.join(target), "old").unwrap();
    let v = Vault::open(root).unwrap();
    let old = v.workspace().unwrap();
    let mut ws = old.clone();
    ws.journal.library = "Templates".into();
    ws.journal.templates = true;
    v.save_workspace(&old, &ws).unwrap();
    let plan = vault::NoteCapture::prepare_template_overwrite(root, source, target, None).unwrap();
    assert_eq!(plan.plan().insert, "# A\n");
    let token = plan.token().to_owned();
    fs::write(root.join(source), "changed").unwrap();
    assert!(plan.commit(&token).is_err());
    assert_eq!(fs::read_to_string(root.join(target)).unwrap(), "old");
}
