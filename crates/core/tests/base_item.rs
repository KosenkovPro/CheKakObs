use std::fs;
use vault::VaultReader;

const BASE: &str = "Tasks.base";
const SOURCE: &str = r#"filters:
  and:
    - file.inFolder("Projects")
    - file.hasTag("review")
views:
  - type: table
    name: Open
    filters: 'file.inFolder("Projects/A") && status == "pending" && done == false'
    order: [file.name, status, done]
  - type: table
    name: Choice
    filters: 'status == "x" || status == "y"'
    order: [file.name]
"#;

#[test]
fn base_item_uses_both_filters_and_preserves_input_encoding() {
    let dir = tempfile::Builder::new()
        .prefix("CKReader-")
        .tempdir()
        .unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("Projects/A")).unwrap();
    fs::write(root.join(BASE), SOURCE).unwrap();
    let reader = VaultReader::open(root).unwrap();
    let plan = reader
        .base_catalog()
        .unwrap()
        .plan_item(
            BASE,
            0,
            Some("Open"),
            Some("One"),
            "\u{feff}body\r\nnext\r\n",
        )
        .unwrap();
    let (path, text, index, partial, token) = plan.preview();
    assert_eq!(path, "Projects/A/One.md");
    assert_eq!(index, 0);
    assert!(!partial);
    assert!(text.starts_with("\u{feff}---\r\n"));
    assert!(text.ends_with("body\r\nnext\r\n"));
    let target = root.join(path);
    assert!(!target.exists());
    let expected = text.to_owned();
    let token = token.to_owned();
    plan.commit(&token).unwrap();
    assert_eq!(fs::read_to_string(target).unwrap(), expected);
    assert_eq!(fs::read_to_string(root.join(BASE)).unwrap(), SOURCE);
    let (_, doc) = reader.base_catalog().unwrap().query(BASE, 0, None).unwrap();
    let table = doc.table.unwrap();
    assert_eq!(table.rows.len(), 1);
    assert_eq!(table.rows[0].path, "Projects/A/One.md");
}

#[test]
fn base_item_does_not_guess_or_overwrite_after_preview() {
    let dir = tempfile::Builder::new()
        .prefix("CKReader-")
        .tempdir()
        .unwrap();
    let root = dir.path();
    fs::create_dir(root.join("Projects")).unwrap();
    fs::write(root.join(BASE), SOURCE).unwrap();
    let reader = VaultReader::open(root).unwrap();
    let plan = || {
        reader
            .base_catalog()
            .unwrap()
            .plan_item(BASE, 1, None, Some("Two"), "")
            .unwrap()
    };
    let first = plan();
    let (path, text, _, partial, token) = first.preview();
    assert!(partial && !text.contains("status"));
    let target = root.join(path);
    let token = token.to_owned();
    assert!(plan().commit("invalid").is_err());
    let second = plan();
    fs::write(root.join(BASE), format!("{SOURCE}\n")).unwrap();
    assert!(first.commit(&token).is_err());
    assert!(!target.exists());
    fs::write(root.join(BASE), SOURCE).unwrap();
    fs::write(&target, "other").unwrap();
    assert!(second.commit(&token).is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "other");
}

#[test]
fn desktop_item_binds_view_and_embedded_source() {
    use vault::{UiLanguage, Vault};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("Projects/A")).unwrap();
    let host = "Host.md";
    fs::write(
        root.join(host),
        format!("\x60\x60\x60base\n{SOURCE}\x60\x60\x60\n"),
    )
    .unwrap();
    let mut vault = Vault::open(root).unwrap();
    let ws = vault.workspace().unwrap();
    let body = fs::read_to_string(root.join(host)).unwrap();
    let vault::bases::Embed::Block { source, .. } = vault::bases::live_bases(&body)[0].bind(host)
    else {
        panic!("Expected inline base");
    };
    let doc = vault.base_source(source.to_string(), 0, || false).unwrap();
    assert!(
        vault
            .plan_base_item(host, (&doc, 1), &ws, UiLanguage::En, None, "")
            .is_err()
    );
    let card = vault
        .plan_base_item(host, (&doc, 0), &ws, UiLanguage::En, None, "")
        .unwrap();
    assert_eq!(card.path(), "Projects/A/Untitled.md");
    assert!(!card.partial_filters());
    fs::write(root.join(host), "changed").unwrap();
    assert!(vault.create_kanban_card(&card).is_err());
    assert!(!root.join(card.path()).exists());
}
