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

#[test]
fn mixed_folder_moves_documents_verbatim_and_undo_checks_revisions() {
    let (d, _) = sample();
    let r = d.path();
    let canvas = "\u{feff}{\"nodes\": [], \"edges\": []}\r\n";
    let base = "\u{feff}# saved\r\nviews:\r\n  - type: table\r\n    name: List\r\n";
    fs::write(r.join("A/Map.canvas"), canvas).unwrap();
    fs::write(r.join("A/List.base"), base).unwrap();
    fs::write(r.join("Links.md"), "![[A/Map.canvas]]\n![[A/List.base]]").unwrap();
    let mut v = Vault::open(r).unwrap();
    let plan = v.plan_rename("A/", "Z/B").unwrap();
    v.apply_rename(plan, LinkPolicy::Once).unwrap();
    assert_eq!(
        fs::read_to_string(r.join("Z/B/Map.canvas")).unwrap(),
        canvas
    );
    assert_eq!(fs::read_to_string(r.join("Z/B/List.base")).unwrap(), base);
    assert_eq!(
        v.read("Links.md").unwrap().text,
        "![[Z/B/Map.canvas]]\n![[Z/B/List.base]]"
    );
    fs::write(r.join("Z/B/List.base"), format!("{base}# changed\r\n")).unwrap();
    assert!(v.undo_moves().is_err());
    assert!(!r.join("A").exists());
    fs::write(r.join("Z/B/List.base"), base).unwrap();
    v.undo_moves().unwrap();
    assert_eq!(fs::read_to_string(r.join("A/List.base")).unwrap(), base);
    assert_eq!(fs::read_to_string(r.join("A/Map.canvas")).unwrap(), canvas);
    assert_eq!(
        v.read("Links.md").unwrap().text,
        "![[A/Map.canvas]]\n![[A/List.base]]"
    );
}

#[test]
fn unknown_fields_block_direct_and_parent_moves_before_writing() {
    for (name, raw) in [
        ("Map.canvas", r#"{"nodes":[],"edges":[],"custom":true}"#),
        (
            "List.base",
            "views:\n  - type: table\n    name: List\n    custom: true\n",
        ),
    ] {
        let (d, _) = sample();
        let r = d.path();
        let source = format!("A/{name}");
        fs::write(r.join(&source), raw).unwrap();
        let v = Vault::open(r).unwrap();
        assert!(v.plan_rename(&source, &format!("Z/{name}")).is_err());
        assert!(v.plan_rename("A/", "Z/B").is_err());
        assert_eq!(fs::read_to_string(r.join(source)).unwrap(), raw);
        assert!(!r.join("Z/B").exists());
    }
}

#[test]
fn historical_documents_follow_moves_but_cannot_restore_from_a_reused_name() {
    let (d, _) = sample();
    let r = d.path();
    let canvas =
        r#"{"nodes":[{"id":"a","x":0,"y":0,"width":80,"height":90,"type":"text","text":"old"}]}"#;
    let base = "views:\r\n  - type: table\r\n    name: First\r\n";
    fs::write(r.join("A/Map.canvas"), canvas).unwrap();
    fs::write(r.join("A/List.base"), base).unwrap();
    let mut v = Vault::open(r).unwrap();
    let board = v.board("A/Map.canvas").unwrap();
    let draft = board.card_draft("A/Map.canvas", "a").unwrap();
    v.apply_card(&v.plan_card_text(&draft, "new").unwrap(), true)
        .unwrap();
    let doc = v.base("A/List.base", 0, || false).unwrap();
    let plan = v.plan_base_rename("A/List.base", &doc, "Second").unwrap();
    v.apply_base_rename(&plan, true).unwrap();

    for (from, to) in [("A/", "Z/B"), ("Z/B/", "Z/C")] {
        let plan = v.plan_rename(from, to).unwrap();
        v.apply_rename(plan, LinkPolicy::Once).unwrap();
    }
    let v = Vault::open(r).unwrap();
    let key = v.board("Z/C/Map.canvas").unwrap().history("Z/C/Map.canvas");
    let snapshots = v.canvas_history(&key).unwrap();
    assert_eq!(snapshots[0].origin(), "A/Map.canvas");
    let restore = v.plan_canvas_restore(&snapshots[0]).unwrap();
    let path = "Z/C/List.base";
    let catalog = v.recovery_catalog(|| false).unwrap();
    assert!(catalog.paths().iter().any(|p| p == "A/List.base"));
    assert!(catalog.matches_current_path("A/List.base", path));
    assert!(catalog.matches_path("A/List.base", "z/c/list"));
    let doc = v.base(path, 0, || false).unwrap();
    let rev = doc.file_revision().unwrap();
    let versions = v.base_history(path, rev, || false).unwrap();
    assert_eq!(versions[0].origin(), "A/List.base");
    let restore_base = v.plan_base_restore(path, rev, &versions[0]).unwrap();
    let current = fs::read_to_string(r.join(path)).unwrap();
    assert_eq!(
        v.previous_base_name(path, 0, &current).unwrap().as_deref(),
        Some("First")
    );

    // Reuse both names without refreshing the in-memory file index.
    fs::create_dir(r.join("A")).unwrap();
    fs::write(r.join("A/Map.canvas"), canvas).unwrap();
    fs::write(r.join("A/List.base"), base).unwrap();
    assert!(v.canvas_history(&key).unwrap().is_empty());
    assert!(v.base_history(path, rev, || false).unwrap().is_empty());
    let catalog = v.recovery_catalog(|| false).unwrap();
    assert!(!catalog.matches_current_path("A/List.base", path));
    assert!(!catalog.matches_current_path("A/Map.canvas", "Z/C/Map.canvas"));
    assert!(v.restore_canvas(&restore, true).is_err());
    assert!(v.apply_base_rename(&restore_base, true).is_err());
    assert_eq!(fs::read_to_string(r.join(path)).unwrap(), current);
    assert_eq!(
        fs::read_to_string(r.join("Z/C/Map.canvas")).unwrap(),
        canvas.replace("old", "new")
    );
    fs::rename(r.join("A"), r.join("Other")).unwrap();
    let restore = v.plan_canvas_restore(&snapshots[0]).unwrap();
    v.restore_canvas(&restore, true).unwrap();
    v.apply_base_rename(&v.plan_base_restore(path, rev, &versions[0]).unwrap(), true)
        .unwrap();
    assert_eq!(fs::read_to_string(r.join(path)).unwrap(), base);
    assert_eq!(
        fs::read_to_string(r.join("Z/C/Map.canvas")).unwrap(),
        canvas
    );
}

#[test]
fn canvas_undo_checks_original_content_after_move_and_redo_checks_the_new_path() {
    let (d, _) = sample();
    let r = d.path();
    let raw =
        r#"{"nodes":[{"id":"a","x":0,"y":0,"width":80,"height":90,"type":"text","text":"old"}]}"#;
    let original = "A/Map.canvas";
    let moved = "Z/Map.canvas";
    fs::write(r.join(original), raw).unwrap();
    let mut v = Vault::open(r).unwrap();
    let draft = v
        .board(original)
        .unwrap()
        .card_draft(original, "a")
        .unwrap();
    let edit = v.plan_card_text(&draft, "new").unwrap();
    let mut step = v.apply_card_with_undo(&edit, true).unwrap().unwrap();
    let plan = v.plan_rename(original, moved).unwrap();
    v.apply_rename(plan, LinkPolicy::Once).unwrap();
    assert!(v.plan_canvas_step(&step).is_err());
    step.relocate(original, moved);
    assert!(step.matches(moved, &v.board(moved).unwrap()));
    let undo = v.plan_canvas_step(&step).unwrap();
    fs::write(r.join(moved), raw.replace("old", "ext")).unwrap();
    assert!(!step.matches(moved, &v.board(moved).unwrap()));
    assert!(v.plan_canvas_step(&step).is_err());
    assert!(v.restore_canvas(&undo, true).is_err());
    fs::write(r.join(moved), raw.replace("old", "new")).unwrap();
    let inverse = v.restore_canvas_with_undo(&undo, true).unwrap().unwrap();
    assert_eq!(fs::read_to_string(r.join(moved)).unwrap(), raw);
    v.restore_canvas(&v.plan_canvas_step(&inverse).unwrap(), true)
        .unwrap();
    assert_eq!(
        fs::read_to_string(r.join(moved)).unwrap(),
        raw.replace("old", "new")
    );
    assert!(!r.join(original).exists());
}

#[test]
fn rewrite_and_undo_expire_link_sources_in_search_and_graph() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    fs::write(r.join("North.md"), "plain").unwrap();
    fs::write(r.join("Index.md"), "[[North]]").unwrap();
    fs::write(r.join("Stable.md"), "unrelated").unwrap();
    let mut v = Vault::open(r).unwrap();
    let search = vault::SearchIndex::default();
    let (_, mut graph) = v.graph_snapshot(None, || false).unwrap();
    assert_eq!(search.find(&v, "South", 0, true, || false, |_| {}).files, 0);
    let plan = v.plan_rename("North.md", "South.md").unwrap();
    let changed = plan.rewritten_paths();
    assert!(changed.contains("Index.md"));
    v.apply_rename(plan, LinkPolicy::Once).unwrap();
    let search = search.after_rewrite(&changed);
    graph.forget_rewritten(&changed);
    let (_, mut next) = v.graph_snapshot(Some(&graph), || false).unwrap();
    assert_eq!(next.reused, 1);
    assert_eq!(
        search.find(&v, "South", 0, true, || false, |_| {}),
        v.find("South", 0, true, || false)
    );
    let (_, restored) = v.undo_moves_with_changes(None).unwrap();
    assert_eq!(changed, restored);
    let search = search.after_rewrite(&restored);
    next.forget_rewritten(&restored);
    let (_, again) = v.graph_snapshot(Some(&next), || false).unwrap();
    assert_eq!(again.reused, 1);
    assert_eq!(
        search.find(&v, "North", 0, true, || false, |_| {}),
        v.find("North", 0, true, || false)
    );
}
