use super::*;
fn request(v: &Vault, to: &str, selection: Option<Range<usize>>) -> ComposeRequest {
    ComposeRequest {
        heading: None,
        from: "А.md".into(),
        rev: v.read("А.md").unwrap().rev,
        to: to.into(),
        selection,
        mode: if v.contains_note(to) {
            PlacementMode::Append
        } else {
            PlacementMode::New
        },
        replacement: Replacement::Link,
        template: String::new(),
    }
}
fn sample() -> (tempfile::TempDir, Vault) {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir(d.path().join("Папка")).unwrap();
    fs::write(
        d.path().join("А.md"),
        "\u{feff}До\r\n# Цель\r\nТекст [ссылка](./Сосед.md) ![](./фото.png)\r\n# После\r\nХвост",
    )
    .unwrap();
    fs::write(
        d.path().join("Сосед.md"),
        "[[А#Цель|подпись]] [всё](А.md) `[[А]]`",
    )
    .unwrap();
    fs::write(d.path().join("Папка/Б.md"), "---\nx: 007\n---\nБ").unwrap();
    fs::write(d.path().join("фото.png"), b"asset").unwrap();
    let v = Vault::open(d.path()).unwrap();
    (d, v)
}
fn bytes(v: &Vault) -> Vec<(String, Vec<u8>)> {
    v.paths
        .iter()
        .map(|p| (p.clone(), fs::read(v.root.join(p)).unwrap()))
        .collect()
}
#[test]
fn extract_nested_links_requalifies_both_forms_and_restores_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let src = "# Old\n> ## Quote\n> inside\n\n- ## Item\n  detail\n\n# Tail\n";
    for (name, body) in [
        ("А.md", src),
        ("B.md", "# New\n"),
        ("Ref.md", "[[А#Old#Quote|title]] [read](А.md#Old#Item)"),
    ] {
        fs::write(dir.path().join(name), body).unwrap();
    }
    let mut v = Vault::open(dir.path()).unwrap();
    let before = bytes(&v);
    let span = src.find('>').unwrap()..src.find("# Tail").unwrap();
    let req = request(&v, "B.md", Some(span));
    let plan = v.plan_composition(req).unwrap();
    assert_eq!(bytes(&v), before);
    v.apply_composition(plan).unwrap();
    let links = v.read("Ref.md").unwrap().text;
    assert_eq!(links, "[[B#Quote|title]] [read](B.md#Item)");
    let dest = v.read("B.md").unwrap().text;
    for name in ["Quote", "Item"] {
        let row = crate::fragment_row(&dest, &format!("#{name}")).unwrap();
        assert!(dest.lines().nth(row as usize).unwrap().ends_with(name));
    }
    v.undo_composition().unwrap();
    assert_eq!(bytes(&v), before);
}

#[test]
fn merge_cannot_capture_an_unresolved_nested_address() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("А.md"), "# Moved\n> ## Quote\n> text").unwrap();
    fs::write(dir.path().join("B.md"), "# B\n[[#Moved#Quote]]").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let before = bytes(&v);
    let req = request(&v, "B.md", None);
    let err = v.plan_composition(req).err().unwrap();
    assert!(err.contains("Moved#Quote"));
    assert_eq!(bytes(&v), before);
}

#[test]
fn extract_links_alias_asset_and_reopen_undo() {
    let (d, mut v) = sample();
    let original = bytes(&v);
    let s = v.read("А.md").unwrap().text;
    let r = s.find('#').unwrap()..s.find("# После").unwrap();
    let req = request(&v, "Папка/Идея.md", Some(r));
    let p = v.plan_composition(req).unwrap();
    assert_eq!(p.files().count(), 3);
    assert_eq!(original, bytes(&v));
    v.apply_composition(p).unwrap();
    assert_eq!(
        v.read("А.md").unwrap().text,
        "До\n[[Папка/Идея]]\n# После\nХвост"
    );
    assert_eq!(
        v.read("Сосед.md").unwrap().text,
        "[[Папка/Идея#Цель|подпись]] [всё](А.md) `[[А]]`"
    );
    assert_eq!(
        fs::read_to_string(d.path().join("Папка/Идея.md")).unwrap(),
        "\u{feff}# Цель\r\nТекст [ссылка](../Сосед.md) ![](../фото.png)\r\n"
    );
    let mut again = Vault::open(d.path()).unwrap();
    again.undo_composition().unwrap();
    assert_eq!(original, bytes(&again));
    assert!(!d.path().join("Папка/Идея.md").exists());
    assert!(again.undo_composition().is_err());
}
#[test]
fn merge_both_orders_restore_and_trash() {
    for mode in [
        PlacementMode::Append,
        PlacementMode::Prepend,
        PlacementMode::New,
    ] {
        let (d, mut v) = sample();
        let original = bytes(&v);
        let to = if mode == PlacementMode::New {
            "Папка/В.md"
        } else {
            "Папка/Б.md"
        };
        let mut req = request(&v, to, None);
        req.mode = mode;
        let p = v.plan_composition(req).unwrap();
        v.apply_composition(p).unwrap();
        assert!(!d.path().join("А.md").exists());
        assert_eq!(v.deleted().unwrap()[0].path, "А.md");
        let text = v.read(to).unwrap().text;
        if mode != PlacementMode::New {
            assert!(text.starts_with("---\nx: 007\n---\n"))
        }
        if mode == PlacementMode::Prepend {
            assert!(text.ends_with("Хвост\n\nБ"))
        }
        if mode == PlacementMode::Append {
            assert!(text.contains("Б\n\nДо"))
        }
        assert!(
            v.read("Сосед.md")
                .unwrap()
                .text
                .contains(&format!("[всё]({to})"))
        );
        v.undo_composition().unwrap();
        assert_eq!(original, bytes(&v))
    }
}
#[test]
fn extract_existing_and_restore_lost_line_endings() {
    for replacement in [Replacement::Embed, Replacement::Empty] {
        let (_d, mut v) = sample();
        let original = bytes(&v);
        let text = v.read("А.md").unwrap().text;
        let mut req = request(&v, "Папка/Б.md", Some(0..text.len()));
        req.replacement = replacement;
        let plan = v.plan_composition(req).unwrap();
        v.apply_composition(plan).unwrap();
        assert_eq!(
            v.read("А.md").unwrap().text,
            if replacement == Replacement::Embed {
                "![[Папка/Б]]"
            } else {
                ""
            }
        );
        v.undo_composition().unwrap();
        assert_eq!(original, bytes(&v));
    }
}
#[test]
fn partial_selection_stale_plan_conflicting_headers_and_external_edit() {
    let (d, mut v) = sample();
    for r in [
        0..1,
        0..0,
        0..usize::MAX,
        0..v.read("А.md").unwrap().text.find("ссылка").unwrap(),
    ] {
        assert!(v.plan_composition(request(&v, "Б.md", Some(r))).is_err())
    }
    let req = request(&v, "Папка/Б.md", None);
    let plan = v.plan_composition(req.clone()).unwrap();
    fs::write(d.path().join("Сосед.md"), "[[А]] изменено").unwrap();
    let before = bytes(&v);
    assert!(v.apply_composition(plan).is_err());
    assert_eq!(bytes(&v), before);
    fs::write(d.path().join("А.md"), "---\nк: 1\n---\nbody").unwrap();
    assert!(v.plan_composition(request(&v, "Папка/Б.md", None)).is_err());
    assert!(
        v.plan_composition(request(&v, "Папка/Б.md", Some(0..3)))
            .is_err()
    );
    fs::write(d.path().join("А.md"), "body").unwrap();
    let p = v.plan_composition(request(&v, "Папка/Б.md", None)).unwrap();
    v.apply_composition(p).unwrap();
    fs::write(d.path().join("Сосед.md"), "новая версия").unwrap();
    let current = bytes(&v);
    assert!(v.undo_composition().is_err());
    assert_eq!(bytes(&v), current);
    assert!(!d.path().join("А.md").exists());
}
#[test]
fn template_is_stable_and_content_is_not_reinterpreted() {
    let (d, mut v) = sample();
    v.create(
        "Бланк.md",
        "# {{newTitle}}\nИз {{fromTitle}} {{date:YYYY}}\n{{content}}",
    )
    .unwrap();
    fs::write(d.path().join("А.md"), "{{date:YYYY}}").unwrap();
    let mut req = request(&v, "Идея.md", Some(0.."{{date:YYYY}}".len()));
    req.template = "Бланк.md".into();
    let plan = v.plan_composition(req.clone()).unwrap();
    let text = plan.preview().to_string();
    assert!(text.starts_with("# Идея\nИз А "));
    assert!(text.ends_with("\n{{date:YYYY}}"));
    v.apply_composition(plan).unwrap();
    assert_eq!(v.read("Идея.md").unwrap().text, text);
    v.undo_composition().unwrap();
    fs::write(d.path().join("Бланк.md"), "Без переменной").unwrap();
    assert_eq!(
        v.plan_composition(req).unwrap().preview(),
        "Без переменной\n\n{{date:YYYY}}"
    );
}
#[test]
fn read_only_incoming_preserves_previous_undo() {
    let (d, mut v) = sample();
    let original = bytes(&v);
    let p = v
        .plan_composition(request(&v, "Новая.md", Some(0.."До".len())))
        .unwrap();
    v.apply_composition(p).unwrap();
    let current = bytes(&v);
    let next = v.plan_composition(request(&v, "Папка/Б.md", None)).unwrap();
    let incoming = d.path().join("Сосед.md");
    let previous = fs::metadata(&incoming).unwrap().permissions();
    let mut locked = previous.clone();
    locked.set_readonly(true);
    fs::set_permissions(&incoming, locked).unwrap();
    let outcome = v.apply_composition(next);
    fs::set_permissions(&incoming, previous).unwrap();
    assert!(outcome.is_err());
    assert_eq!(bytes(&v), current);
    v.undo_composition().unwrap();
    assert_eq!(bytes(&v), original);
}

#[test]
fn interrupted_composition() {
    if let Some(dir) = std::env::var_os("CK_COMPOSE_CHILD") {
        let mut v = Vault::open(Path::new(&dir)).unwrap();
        let p = v.plan_composition(request(&v, "Папка/Б.md", None)).unwrap();
        v.apply_composition(p).unwrap();
        v.undo_composition().unwrap();
        panic!("missed interruption")
    }
    for point in ["compose-target", "compose-source", "compose-reverting"] {
        let (d, v) = sample();
        let original = bytes(&v);
        let done = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "composer::tests::interrupted_composition"])
            .env("CK_COMPOSE_CHILD", d.path())
            .env("CK_TEST_INTERRUPT", point)
            .status()
            .unwrap();
        assert_eq!(done.code(), Some(53));
        let mut after = Vault::open(d.path()).unwrap();
        assert!(after.pending_composition().unwrap());
        let current = bytes(&after);
        let journal = after.rename_dir().unwrap().join("compose.json");
        let before = fs::read(&journal).unwrap();
        let held = NoteLock::acquire(&d.path().join(if point == "compose-reverting" {
            "А.md"
        } else {
            "Папка/Б.md"
        }))
        .unwrap();
        assert!(
            after
                .undo_composition()
                .unwrap_err()
                .contains("другом окне")
        );
        assert_eq!(fs::read(journal).unwrap(), before);
        assert_eq!(bytes(&Vault::open(d.path()).unwrap()), current);
        drop(held);
        after.undo_composition().unwrap();
        assert_eq!(bytes(&after), original);
        assert!(!after.pending_composition().unwrap())
    }
}

#[test]
fn separate_profiles_compose_and_undo() {
    const STAGE: &str = "CK_COMPOSE_PROFILE_STAGE";
    const NEW: &str = "Папка/Идея.md";
    const EXISTING: &str = "Папка/Б.md";
    if let Ok(stage) = std::env::var(STAGE) {
        let dir = std::env::current_dir().unwrap();
        assert!(dir.starts_with(std::env::temp_dir()));
        let mut v = Vault::open(&dir).unwrap();
        let journal = v.rename_dir().unwrap().join("compose.json");
        let previous = fs::read(&journal).ok();
        let before = bytes(&v);
        let trash = v.deleted().unwrap().len();
        let result = if stage.contains("undo") {
            v.undo_composition().map(|_| ())
        } else {
            let target = if stage.contains("new") { NEW } else { EXISTING };
            let text = v.read("А.md").unwrap().text;
            let selection = stage
                .contains("extract")
                .then(|| text.find('#').unwrap()..text.find("# После").unwrap());
            let mut req = request(&v, target, selection);
            if stage.contains("prepend") {
                req.mode = PlacementMode::Prepend;
            }
            let plan = v.plan_composition(req).unwrap();
            assert!(plan.files().any(|name| name == "Сосед.md"));
            v.apply_composition(plan)
        };
        if stage.starts_with("blocked") {
            let e = result.unwrap_err();
            assert!(e.contains("другом окне"), "{stage}: {e}");
            assert_eq!(previous, fs::read(journal).ok(), "{stage}");
            assert_eq!(before, bytes(&Vault::open(&dir).unwrap()));
            assert_eq!(trash, v.deleted().unwrap().len());
            assert!(!v.pending_composition().unwrap());
        } else {
            result.unwrap();
        }
        return;
    }
    let (d, v) = sample();
    let original = bytes(&v);
    let home = tempfile::tempdir().unwrap();
    let run = |stage: &str| {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "composer::tests::separate_profiles_compose_and_undo",
                "--nocapture",
            ])
            .env(STAGE, stage)
            .env("LOCALAPPDATA", home.path())
            .current_dir(d.path())
            .status()
            .unwrap();
        assert!(status.success(), "{stage}");
    };
    let blocked = |stage: &str, name: &str| {
        let editor = Vault::open(d.path()).unwrap();
        let rev = editor.read(name).unwrap().rev;
        editor
            .save_checked(name, &rev, |raw| {
                run(&format!("blocked-{stage}"));
                Ok(raw.to_owned())
            })
            .unwrap();
    };
    for mode in [
        "merge",
        "prepend",
        "merge-new",
        "extract-new",
        "extract-existing",
    ] {
        blocked(mode, "А.md");
        blocked(mode, "Сосед.md");
        let new = mode.contains("new");
        if !new {
            blocked(mode, EXISTING);
        }
        run(mode);
        if mode == "extract-new" {
            // A rejected second operation must not consume the last undo.
            blocked("merge", EXISTING);
        }
        blocked("undo", if new { NEW } else { EXISTING });
        blocked("undo", "Сосед.md");
        if mode.contains("extract") {
            blocked("undo", "А.md");
        }
        run("undo");
        assert_eq!(original, bytes(&Vault::open(d.path()).unwrap()));
        assert_eq!(fs::read(d.path().join("фото.png")).unwrap(), b"asset");
    }
}

#[test]
fn heading_preview_rejects_stale_bookmarks_and_undo_restores_the_original() {
    let (_dir, mut v) = sample();
    let original = bytes(&v);
    let mut req = request(&v, "А.md", None);
    req.heading = Some((1, "Раздел".into()));
    let initial = v.workspace().unwrap();
    let mut profile = initial.clone();
    let bookmark = Bookmark::heading("А.md", &v.read("А.md").unwrap().text, 1).unwrap();
    profile.targets.insert(bookmark.clone());
    let preview = |v: &Vault, w: &Workspace| {
        v.plan_composition_with_marks_until(req.clone(), w.links, Some(w), || false)
            .unwrap()
    };
    let stale = preview(&v, &initial);
    assert_eq!(stale.heading_bookmark_count(), Some(0));
    v.save_workspace(&initial, &profile).unwrap();
    assert!(
        v.apply_composition_with_marks(stale, Some(&initial))
            .is_err()
    );
    assert_eq!(bytes(&v), original);

    let future = Bookmark::heading("А.md", "# Раздел", 0).unwrap();
    let mut collision = profile.clone();
    collision.targets.insert(future.clone());
    let warning = preview(&v, &collision);
    assert_eq!(warning.heading_bookmark_count(), Some(0));
    assert!(
        warning
            .warnings()
            .iter()
            .any(|message| message.contains("Закладки разделов"))
    );

    let plan = preview(&v, &profile);
    assert_eq!(plan.heading_bookmark_count(), Some(1));
    let next = v
        .apply_composition_with_marks(plan, Some(&profile))
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(next.targets.contains(&future));
    assert!(!next.targets.contains(&bookmark));
    v.save_workspace(&profile, &next).unwrap();
    let (_, restored) = v.undo_composition_with_marks(None, Some(&next)).unwrap();
    assert_eq!(restored.unwrap(), Some(profile));
    assert_eq!(bytes(&v), original);
}
