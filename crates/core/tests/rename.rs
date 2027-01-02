use std::fs;
use vault::{LinkPolicy::*, Vault};
#[test]
fn f2_once_skip_and_undo_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let originals = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
        if std::env::var("CK_SYNTHETIC_CI").as_deref() == Ok("1") {
            "../../target/ci-fixture"
        } else {
            "../../../DebugVault/Originals"
        },
    );
    for name in ["Ёж 42.md", "Обзор.md"] {
        fs::copy(originals.join(name), dir.path().join(name)).unwrap();
    }
    let mut v = Vault::open(dir.path()).unwrap();
    let source = dir.path().join("Ёж 42.md");
    let parent = dir.path().join("Обзор.md");
    let raw = fs::read(&source).unwrap();
    let before = fs::read_to_string(&parent).unwrap();
    let plan = v.plan_rename("Ёж 42.md", "Ёж 43.md").unwrap();
    assert_eq!(plan.files().collect::<Vec<_>>(), [("Обзор.md", 1)]);
    assert_eq!(plan.count(), 1);
    assert!(plan.details()[0].contains("Ёж%2042.md → Ёж%2043.md"));
    assert_eq!(fs::read_to_string(&parent).unwrap(), before);
    v.apply_rename(plan, Once).unwrap();
    let after = before.replace("Ёж%2042.md", "Ёж%2043.md");
    assert_eq!(fs::read_to_string(&parent).unwrap(), after);
    assert_eq!(v.backlinks("Ёж 43.md").unwrap()[0].count, 1);
    assert!(!v.auto_links().unwrap());
    assert!(!source.exists());
    let p = v.plan_rename("Ёж 43.md", "Ёж 44.md").unwrap();
    v.apply_rename(p, Skip).unwrap();
    let report = v.rename_report().unwrap();
    assert!(report.last().unwrap().contains("Ёж%2043.md → Ёж%2044.md"));
    assert_eq!(fs::read_to_string(&parent).unwrap(), after);
    assert_eq!(fs::read(dir.path().join("Ёж 44.md")).unwrap(), raw);
    assert!(v.backlinks("Ёж 44.md").unwrap().is_empty());
    assert!(v.resolve("Обзор.md", "Ёж%2043.md").is_none());
    let mut v = Vault::open(dir.path()).unwrap();
    v.undo_rename().unwrap();
    assert_eq!(fs::read(dir.path().join("Ёж 43.md")).unwrap(), raw);
    assert!(!dir.path().join("Ёж 44.md").exists());
    assert!(v.undo_rename().is_err());
}
#[test]
fn rename_preserves_spelling_code_and_yaml() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Vault::open(dir.path()).unwrap();
    fs::create_dir(dir.path().join("Docs")).unwrap();
    let raw = "\u{feff}---\r\nkey: '[[Old]]'\r\n---\r\n\x60[[Old]]\x60 ![[Old#^id|Alias]] [title](Old.md#Part)\r\n~~~\r\n[[Old]]\r\n~~~\r\n[[Old|text]]";
    v.create("Index.md", raw).unwrap();
    v.create("Old.md", "[[Index]]\n[back](Index.md)").unwrap();
    let plan = v.plan_rename("Old.md", "Docs/New name.md").unwrap();
    assert_eq!(plan.count(), 4);
    fs::create_dir(dir.path().join("Empty")).unwrap();
    v.apply_rename(plan, Always).unwrap();
    let expected = raw
        .replace("Old#", "Docs/New name#")
        .replace("Old.md#", "Docs/New%20name.md#")
        .replace("Old|", "Docs/New name|");
    assert_eq!(
        fs::read_to_string(dir.path().join("Index.md")).unwrap(),
        expected
    );
    assert_eq!(
        v.read("Docs/New name.md").unwrap().text,
        "[[Index]]\n[back](../Index.md)"
    );
    let mut v = Vault::open(dir.path()).unwrap();
    assert!(v.auto_links().unwrap());
    v.ask_about_links().unwrap();
    assert!(!v.auto_links().unwrap());
    v.undo_rename().unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join("Index.md")).unwrap(),
        raw
    );
}
#[test]
fn rename_conflicts_do_not_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Vault::open(dir.path()).unwrap();
    v.create("Обзор.md", "[[Ёж 42]]").unwrap();
    v.create("Ёж 42.md", "target").unwrap();
    let parent = dir.path().join("Обзор.md");
    let stale = v.plan_rename("Ёж 42.md", "Next.md").unwrap();
    fs::write(dir.path().join("Added.md"), "[[Ёж 42]]").unwrap();
    assert!(v.apply_rename(stale, Once).is_err());
    assert!(!dir.path().join("Next.md").exists());
    fs::remove_file(dir.path().join("Added.md")).unwrap();
    let plan = v.plan_rename("Ёж 42.md", "Next.md").unwrap();
    fs::write(&parent, "changed").unwrap();
    assert!(v.apply_rename(plan, Once).is_err());
    assert!(!dir.path().join("Next.md").exists());
    assert!(v.plan_rename("Ёж 42.md", "../Next.md").is_err());
    assert!(v.plan_rename("Ёж 42.md", "Обзор.md").is_err());
    fs::write(&parent, "[[Ёж 42]]").unwrap();
    let plan = v.plan_rename("Ёж 42.md", "Next.md").unwrap();
    v.apply_rename(plan, Once).unwrap();
    fs::write(&parent, "external").unwrap();
    assert!(v.undo_rename().is_err());
    assert_eq!(fs::read_to_string(parent).unwrap(), "external");
    assert!(dir.path().join("Next.md").exists());
    assert!(!dir.path().join("Ёж 42.md").exists());
}

#[test]
fn ambiguous_names_and_canvas_require_review() {
    let dir = tempfile::tempdir().unwrap();
    for folder in ["A", "B"] {
        fs::create_dir(dir.path().join(folder)).unwrap();
        fs::write(dir.path().join(folder).join("Note.md"), folder).unwrap();
    }
    fs::write(
        dir.path().join("Map.canvas"),
        r#"{"nodes":[{"type":"file","file":"A/Note.md","custom":3}]}"#,
    )
    .unwrap();
    fs::write(dir.path().join("Index.md"), "[[Note]] [[A/Note]]").unwrap();
    let mut v = Vault::open(dir.path()).unwrap();
    let before = fs::read(dir.path().join("Map.canvas")).unwrap();
    let plan = v.plan_rename("A/Note.md", "A/Renamed.md").unwrap();
    assert_eq!(plan.warnings().len(), 2);
    assert_eq!(plan.count(), 1);
    v.apply_rename(plan, Once).unwrap();
    assert_eq!(v.read("Index.md").unwrap().text, "[[Note]] [[A/Renamed]]");
    assert_eq!(fs::read(dir.path().join("Map.canvas")).unwrap(), before);
}

#[test]
fn move_attachments_and_undo_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for folder in ["Docs/img", "Archive/Sub/Docs/img"] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    for file in [
        "Docs/img/Фото 1.svg",
        "Docs/книга.pdf",
        "Docs/звук.mp3",
        "Docs/B.base",
        "Docs/C.canvas",
        "Archive/Sub/Docs/img/Фото 1.svg",
    ] {
        fs::write(root.join(file), file).unwrap();
    }
    let raw = "\u{feff}---\r\ncover: '![[./img/Фото 1.svg]]'\r\n---\r\n![[./img/Фото 1.svg|64]] ![a](img/Фото%201.svg)\r\n[doc](книга.pdf#page=2 \"Title\") ![[./звук.mp3]] [[./B.base]] [[./C.canvas]]\r\n![b](<img/Фото 1.svg>) ![[Docs/img/Фото 1.svg]]\r\n`[doc](книга.pdf)` ![remote](https://example.org/a.svg)";
    let expected = raw
        .replace("./img/Фото 1.svg|", "../../Docs/img/Фото 1.svg|")
        .replace("(img/", "(../../Docs/img/")
        .replace("(книга.pdf#", "(../../Docs/книга.pdf#")
        .replace("[[./звук", "[[../../Docs/звук")
        .replace("[[./B", "[[../../Docs/B")
        .replace("[[./C", "[[../../Docs/C")
        .replace("(<img/Фото 1.svg>)", "(<../../Docs/img/Фото%201.svg>)")
        .replace("[[Docs/img/", "[[../../Docs/img/");
    let (a, b) = ("Docs/A.md", "Archive/Sub/A.md");
    fs::write(root.join(a), raw).unwrap();
    let mut v = Vault::open(root).unwrap();
    let malformed = v.plan_rename(a, b).unwrap();
    for path in ["Docs/C.canvas", "Docs/B.base"] {
        assert!(
            malformed
                .warnings()
                .iter()
                .any(|message| message.contains(path))
        );
    }
    let canvas = r#"{"nodes":[],"edges":[]}"#;
    let base = "views:\n  - type: table\n    name: Attachments\n";
    fs::write(root.join("Docs/C.canvas"), canvas).unwrap();
    fs::write(root.join("Docs/B.base"), base).unwrap();
    let plan = v.plan_rename(a, b).unwrap();
    assert_eq!(plan.count(), 8, "{:?}", plan.details());
    assert!(plan.warnings().is_empty(), "{:?}", plan.warnings());
    assert_eq!(fs::read(root.join(a)).unwrap(), raw.as_bytes());
    v.apply_rename(plan, Once).unwrap();
    assert_eq!(fs::read_to_string(root.join(b)).unwrap(), expected);
    assert_eq!(
        v.picture_target(b, "../../Docs/img/Фото%201.svg")
            .unwrap()
            .unwrap(),
        "Docs/img/Фото 1.svg"
    );
    let mut v = Vault::open(root).unwrap();
    v.undo_rename().unwrap();
    assert_eq!(fs::read(root.join(a)).unwrap(), raw.as_bytes());
    for name in [
        "Docs/img/Фото 1.svg",
        "Docs/книга.pdf",
        "Docs/C.canvas",
        "Docs/B.base",
    ] {
        let expected = match name {
            "Docs/C.canvas" => canvas,
            "Docs/B.base" => base,
            _ => name,
        };
        assert_eq!(fs::read_to_string(root.join(name)).unwrap(), expected);
    }
}
#[test]
fn move_attachments_conflict_and_skip() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("D")).unwrap();
    fs::write(root.join("x.png"), "one").unwrap();
    let raw = "![[x.png]] ![](./x.png)";
    fs::write(root.join("A.md"), raw).unwrap();
    let mut v = Vault::open(root).unwrap();
    let plan = v.plan_rename("A.md", "D/A.md").unwrap();
    assert_eq!(plan.count(), 1);
    fs::write(root.join("D/x.png"), "two").unwrap();
    assert!(v.apply_rename(plan, Once).is_err());
    let mut v = Vault::open(root).unwrap();
    let plan = v.plan_rename("A.md", "D/A.md").unwrap();
    assert_eq!(plan.warnings().len(), 1);
    assert_eq!(plan.count(), 1);
    v.apply_rename(plan, Skip).unwrap();
    assert_eq!(fs::read_to_string(root.join("D/A.md")).unwrap(), raw);
}

#[test]
fn move_parenthesized_media_with_titles() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("D")).unwrap();
    fs::write(root.join("mix(1).mp3"), "sound").unwrap();
    fs::write(
        root.join("A.md"),
        "[a](mix(1).mp3 'demo') [b](<mix(1).mp3> (demo))",
    )
    .unwrap();
    let mut v = Vault::open(root).unwrap();
    let plan = v.plan_rename("A.md", "D/A.md").unwrap();
    assert_eq!(plan.count(), 2);
    v.apply_rename(plan, Once).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("D/A.md")).unwrap(),
        "[a](../mix%281%29.mp3 'demo') [b](<../mix%281%29.mp3> (demo))"
    );
}

#[test]
fn continued_caption_uses_one_address_for_graph_reading_and_rename() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Source.md");
    let raw = concat!(
        "\u{feff}---\r\nid: 007 # keep\r\n---\r\n",
        "[Old.md **первая**\r\nвторая 🧭](<Old.md#Part> \"Old.md\") tail\r\n",
        "\r\n~~~md\r\n[example\r\ntext](Old.md)\r\n~~~\r\n"
    );
    fs::write(&file, raw).unwrap();
    fs::write(dir.path().join("Old.md"), "# Part\n").unwrap();
    let mut v = Vault::open(dir.path()).unwrap();
    let index = v.link_index().unwrap();
    let note = v.read("Source.md").unwrap();
    assert_eq!(index.links.len(), 1);
    let edge = &index.links[0];
    assert_eq!(index.nodes[edge.to].path, "Old.md");
    assert_eq!(edge.offset, note.text.find("Old.md#Part"));
    let caption = |lines: &[vault::ReadingLine]| {
        let mut pieces = Vec::new();
        for row in lines {
            for (r, span) in &row.spans {
                if let vault::Inline::Link { from, target } = span {
                    assert_eq!(from, "Source.md");
                    assert_eq!(target, "Old.md#Part");
                    pieces.push(row.text[r.clone()].to_owned());
                }
            }
        }
        pieces
    };
    assert_eq!(
        caption(&v.reading("Source.md").unwrap()),
        ["Old.md первая", "вторая 🧭"]
    );
    let text = note.text.clone();
    let joined = v
        .reading_with_buffers(
            note,
            text,
            None,
            &vault::ReadingBuffers::default().with_strict_line_breaks(true),
        )
        .unwrap();
    assert_eq!(caption(&joined.lines), ["Old.md первая вторая 🧭"]);
    let plan = v.plan_rename("Old.md", "New.md").unwrap();
    assert_eq!(plan.count(), 1);
    v.apply_rename(plan, Once).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        raw.replace("<Old.md#Part>", "<New.md#Part>")
    );
    v.undo_rename().unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
}

#[test]
fn continued_reference_uses_share_one_rewrite_and_keep_their_own_captions() {
    use vault::{InlineJump, LinkEdit, edit_link};
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Source.md");
    let raw = concat!(
        "\u{feff}---\r\nid: 007\r\n---\r\n",
        "[Old.md **один**\r\nдва 🧭][ref] и [три][REF]\r\n\r\n",
        "[ref]: <Old.md#Part> \"Old.md\"\r\n"
    );
    fs::write(&file, raw).unwrap();
    fs::write(dir.path().join("Old.md"), "# Part\n").unwrap();
    let mut v = Vault::open(dir.path()).unwrap();
    let text = v.read("Source.md").unwrap().text;
    let pos = text.find("Old.md#Part").unwrap();
    let address = pos..pos + "Old.md#Part".len();
    assert_eq!(vault::definition_use_count(&text, &address), Some(2));
    let first = InlineJump::NextLink
        .destination(&text, &[(0..0, false)])
        .unwrap();
    assert_eq!(first.total, 2);
    assert_eq!(&text[first.range.clone()], "[Old.md **один**\nдва 🧭][ref]");
    let selection = [(first.range.clone(), true)];
    assert_eq!(
        edit_link(&text, &selection, LinkEdit::Edit)
            .unwrap()
            .selections[0]
            .0,
        address
    );
    let caption = edit_link(&text, &selection, LinkEdit::Caption).unwrap();
    assert_eq!(
        &text[caption.selections[0].0.clone()],
        "Old.md **один**\nдва 🧭"
    );
    assert!(caption.selections[0].1);
    let index = v.link_index().unwrap();
    assert_eq!(index.links.len(), 2);
    assert!(
        index
            .links
            .iter()
            .all(|edge| index.nodes[edge.to].path == "Old.md")
    );
    let rows = v.reading("Source.md").unwrap();
    let mut pieces = Vec::new();
    for row in &rows {
        for (r, span) in &row.spans {
            if let vault::Inline::Link { target, .. } = span {
                assert_eq!(target, "Old.md#Part");
                pieces.push(&row.text[r.clone()]);
            }
        }
    }
    assert_eq!(pieces, ["Old.md один", "два 🧭", "три"]);
    let plan = v.plan_rename("Old.md", "New.md").unwrap();
    assert_eq!(plan.count(), 1);
    v.apply_rename(plan, Once).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        raw.replace("<Old.md#Part>", "<New.md#Part>")
    );
    v.undo_rename().unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
}

#[test]
fn continued_shortcuts_keep_the_original_definition_when_caption_changes() {
    for suffix in ["", "[]"] {
        let text = format!("[first\nsecond]{suffix}\n\n[First Second]: Target.md\n");
        let at = text.find("second").unwrap();
        let selection = [(at..at, false)];
        let edit = vault::edit_link(&text, &selection, vault::LinkEdit::Caption).unwrap();
        let mut out = text.clone();
        out.replace_range(edit.range, &edit.text);
        out.replace_range(edit.selections[0].0.clone(), "updated");
        assert_eq!(
            out,
            "[updated][First Second]\n\n[First Second]: Target.md\n"
        );
        assert_eq!(
            vault::cursor_link(&out, &[(2..2, false)]).unwrap(),
            "Target.md"
        );
        assert!(vault::edit_link(&text, &selection, vault::LinkEdit::ToggleEmbed).is_err());
    }
}

#[test]
fn graph_reading_and_rename_share_media_destinations() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("D")).unwrap();
    fs::write(root.join("mix(1).mp3"), "sound").unwrap();
    fs::write(
        root.join("A.md"),
        "[Микс](mix(1).mp3 'demo') [🎵](<mix(1).mp3> (demo))",
    )
    .unwrap();
    let mut v = Vault::open(root).unwrap();
    for path in ["A.md", "D/A.md"] {
        let index = v.link_index().unwrap();
        let text = v.read(path).unwrap().text;
        assert_eq!(v.reading(path).unwrap()[0].text, "Микс 🎵");
        assert_eq!(index.links.len(), 2);
        for edge in index.links {
            assert_eq!(index.nodes[edge.to].path, "mix(1).mp3");
            assert!(text[edge.offset.unwrap()..].starts_with(&edge.raw));
        }
        if path == "A.md" {
            let plan = v.plan_rename(path, "D/A.md").unwrap();
            v.apply_rename(plan, Once).unwrap();
        }
    }
}

#[test]
fn move_captioned_image_keeps_dimensions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("D")).unwrap();
    fs::write(root.join("рис (1).svg"), "<svg/>").unwrap();
    fs::write(root.join("A.md"), "![Вид|48x32](<рис (1).svg> \"Схема\")").unwrap();
    let mut v = Vault::open(root).unwrap();
    let plan = v.plan_rename("A.md", "D/A.md").unwrap();
    v.apply_rename(plan, Once).unwrap();
    let page = v.reading("D/A.md").unwrap();
    let image = page[0].picture.as_ref().unwrap();
    assert_eq!(image.path, "рис (1).svg");
    assert_eq!(image.size, Some((48, Some(32))));
    assert_eq!(
        v.read("D/A.md").unwrap().text,
        "![Вид|48x32](<../рис%20%281%29.svg> \"Схема\")"
    );
}

#[test]
fn ambiguous_attachment_review_keeps_every_candidate_and_never_guesses() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for folder in ["A", "B", "C"] {
        fs::create_dir(root.join(folder)).unwrap();
        fs::write(root.join(folder).join("A B.png"), folder).unwrap();
    }
    let raw = "![[A B.png|64]] ![img](A%20B.png) ![[C/A B.png|32]]";
    let card = r#"{"nodes":[{"type":"text","id":"card","text":"![[A B.png]]"}]}"#;
    fs::write(root.join("Index.md"), raw).unwrap();
    fs::write(root.join("Map.canvas"), card).unwrap();
    let mut vault = Vault::open(root).unwrap();
    let plan = vault.plan_rename("C/A B.png", "C/Changed.png").unwrap();
    assert_eq!(
        plan.name_matches(),
        &[
            ("A/A B.png".to_owned(), true, true),
            ("B/A B.png".to_owned(), true, true),
            ("C/A B.png".to_owned(), true, false),
        ]
    );
    let item = &plan.document_links()[0];
    assert_eq!(item.before, None);
    assert_eq!(item.after, None);
    assert_eq!(item.alternative_before.as_deref(), Some("C/A B.png"));
    assert!(item.alternative_after.is_some());
    assert_eq!(plan.count(), 1);
    vault.apply_rename(plan, Once).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("Index.md")).unwrap(),
        raw.replace("C/A B", "C/Changed")
    );
    assert_eq!(fs::read_to_string(root.join("Map.canvas")).unwrap(), card);
    vault.undo_rename().unwrap();
    assert_eq!(fs::read_to_string(root.join("Index.md")).unwrap(), raw);
}

#[test]
fn new_attachment_duplicate_qualifies_the_previous_target_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for folder in ["A", "B"] {
        fs::create_dir(root.join(folder)).unwrap();
    }
    fs::write(root.join("A/one.pdf"), "a").unwrap();
    fs::write(root.join("B/two.pdf"), "b").unwrap();
    fs::write(
        root.join("Index.md"),
        "![[one.pdf#page=3|Title]] [[B/one.pdf]]",
    )
    .unwrap();
    let mut vault = Vault::open(root).unwrap();
    let plan = vault.plan_rename("B/two.pdf", "B/one.pdf").unwrap();
    assert_eq!(plan.name_matches().len(), 2);
    assert!(plan.warnings().iter().any(|w| w.contains("B/one.pdf")));
    vault.apply_rename(plan, Once).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("Index.md")).unwrap(),
        "![[A/one.pdf#page=3|Title]] [[B/one.pdf]]"
    );
}

#[test]
fn percent_encoded_separator_is_qualified_unless_a_literal_filename_wins() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for folder in ["A", "B"] {
        fs::create_dir(root.join(folder)).unwrap();
        fs::write(root.join(folder).join("Note.md"), folder).unwrap();
    }
    fs::write(root.join("Index.md"), "[[A%2FNote#Title|See]]").unwrap();
    let vault = Vault::open(root).unwrap();
    let plan = vault.plan_rename("A/Note.md", "A/Moved.md").unwrap();
    assert_eq!(plan.count(), 1);
    assert!(plan.name_matches().is_empty());
    for folder in ["A", "B"] {
        fs::write(root.join(folder).join("A%2FNote.md"), folder).unwrap();
    }
    let vault = Vault::open(root).unwrap();
    assert_eq!(vault.link_targets("Index.md", "A%2FNote#Title").len(), 2);
}
