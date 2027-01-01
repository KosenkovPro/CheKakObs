use std::fs;
use vault::{SearchOrder, Vault, mentions::Options};

fn fixture() -> (tempfile::TempDir, Vault) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for folder in ["А", "Б", "Архив"] {
        fs::create_dir(dir.join(folder)).unwrap()
    }
    for (name, body) in [
        (
            "А/Маяк.md",
            "---\naliases: [Свет, Берег моря]\n---\nМаяк [[Маяк]]",
        ),
        ("Б/Маяк.md", "Другой"),
        (
            "А/Здесь.md",
            "[[Маяк#Раздел|Свет]] и [Маяк](Маяк.md)\n\nСветлый маяк! Берег моря. Свет.",
        ),
        ("Б/Рядом.md", "[[Маяк]] [Свет](../А/Маяк.md)"),
        ("Архив/Старый.md", "Свет [[А/Маяк]]"),
        (
            "Полотно.canvas",
            r#"{"nodes":[{"type":"file","file":"А/Маяк.md"}],"edges":[]}"#,
        ),
        (
            "Защита.md",
            "---\naliases: [Маяк]\n---\n`Маяк` #Маяк <!-- Свет --> %% Маяк %% https://example.test/Свет [Маяк](https://a)\n~~~rust\nСвет [[А/Маяк]]\n~~~\n\n    Маяк\n",
        ),
    ] {
        fs::write(dir.join(name), body).unwrap()
    }
    let v = Vault::open(dir).unwrap();
    (tmp, v)
}
#[test]
fn separated_and_filtered_contexts() {
    let (_tmp, v) = fixture();
    let mut options = Options {
        excluded: "Архив".into(),
        ..Default::default()
    };
    let r = v.mentions("А/Маяк.md", &options, || false).unwrap();
    assert_eq!(r.linked.len(), 4, "{r:?}");
    assert_eq!(r.linked.iter().map(|g| g.count).sum::<usize>(), 5);
    assert_eq!(r.plain.len(), 1, "{r:?}");
    let hits = &r.plain[0].hits;
    assert_eq!(
        hits.iter().map(|h| h.text.as_str()).collect::<Vec<_>>(),
        ["маяк", "Берег моря", "Свет"]
    );
    assert_eq!(hits[0].row, 2);
    assert_eq!(hits[0].before, "Светлый ");
    assert_eq!(r.linked[0].hits[0].text, "[[Маяк#Раздел|Свет]]");
    assert!(!r.linked[0].hits[0].can_link());
    options.filter = "path:Б/".into();
    let r = v.mentions("А/Маяк.md", &options, || false).unwrap();
    assert_eq!(r.linked.len(), 1);
    assert_eq!(r.linked[0].count, 1);
    assert_eq!(r.linked[0].hits[0].text, "[Свет](../А/Маяк.md)");
    options.filter = "(".into();
    assert!(v.mentions("А/Маяк.md", &options, || false).is_err());
    options.filter.clear();
    assert!(v.mentions("А/Маяк.md", &options, || true).is_err())
}

#[test]
fn only_one_occurrence_preserving_bytes_and_revisions() {
    let (tmp, v) = fixture();
    let path = tmp.path().join("А/Здесь.md");
    let body = "\u{feff}---\r\nnumber: 007\r\n---\r\nДо\r\nСвет и Свет\r\nпосле\r\n";
    fs::write(&path, body).unwrap();
    let options = Options {
        filter: "file:Здесь".into(),
        expanded: true,
        ..Default::default()
    };
    let r = v.mentions("А/Маяк.md", &options, || false).unwrap();
    let h = &r.plain[0].hits[1];
    assert!(h.before.ends_with("До\nСвет и "));
    assert_eq!(h.after, "\nпосле\n");
    let n = v.link_mention(h).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        body.replace("и Свет", "и [[А/Маяк|Свет]]")
    );
    assert_eq!(
        v.resolve(&n.path, &n.links[0]).as_deref(),
        Some("А/Маяк.md")
    );
    assert!(v.link_mention(&r.plain[0].hits[0]).is_err());
    let r = v.mentions("А/Маяк.md", &options, || false).unwrap();
    assert_eq!((r.linked[0].count, r.plain[0].count), (1, 1));
    assert!(r.plain[0].hits[0].can_link());
    fs::write(tmp.path().join("А/Маяк.md"), "Другая цель").unwrap();
    assert!(v.link_mention(&r.plain[0].hits[0]).is_err());
    assert_eq!(v.read("А/Здесь.md").unwrap().rev, n.rev)
}

#[test]
fn alias_separator_is_not_a_table() {
    let (tmp, v) = fixture();
    let path = tmp.path().join("А/Здесь.md");
    let body = "Свет и [[А/Маяк|Свет]]\n\n| Имя | Год |\n| --- | --- |\n| Свет | 2025 |\n";
    fs::write(&path, body).unwrap();
    let options = Options {
        filter: "file:Здесь".into(),
        ..Default::default()
    };
    let r = v.mentions("А/Маяк.md", &options, || false).unwrap();
    let hits = &r.plain[0].hits;
    assert_eq!(hits.len(), 2);
    assert!(hits[0].can_link());
    assert!(!hits[0].in_table());
    assert!(hits[1].can_link() && hits[1].in_table());
    let out = v.link_mention(&hits[0]).unwrap();
    assert_eq!(out.text, body.replacen("Свет", "[[А/Маяк|Свет]]", 1));
    assert!(v.link_mention(&hits[1]).is_err());
    let fresh = v.mentions("А/Маяк.md", &options, || false).unwrap();
    let cell = &fresh.plain[0].hits[0];
    assert!(cell.can_link() && cell.in_table());
    let updated = v.link_mention(cell).unwrap();
    assert_eq!(
        updated.text,
        out.text.replace("| Свет |", "| [[А/Маяк\\|Свет]] |")
    );
    assert_eq!(
        vault::markdown_rows(&updated.text)
            .last()
            .unwrap()
            .cells
            .len(),
        2
    );
}
#[test]
fn order_and_shadowed_target() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("А")).unwrap();
    for name in ["Маяк.md", "А/Маяк.md", "А/Я.md", "А/Б.md"] {
        fs::write(root.join(name), "Маяк").unwrap()
    }
    let v = Vault::open(root).unwrap();
    let options = Options {
        order: SearchOrder::NameDescending,
        ..Default::default()
    };
    let r = v.mentions("Маяк.md", &options, || false).unwrap();
    assert_eq!(r.plain[0].path, "А/Я.md");
    let n = v.link_mention(&r.plain[0].hits[0]).unwrap();
    assert_eq!(n.text, "[[../Маяк|Маяк]]");
    assert_eq!(v.resolve(&n.path, &n.links[0]).as_deref(), Some("Маяк.md"))
}

#[test]
fn mention_navigation_checks_the_whole_revision_and_preserves_exact_utf8_spans() {
    let (_tmp, v) = fixture();
    let r = v
        .mentions("А/Маяк.md", &Options::default(), || false)
        .unwrap();
    for groups in [&r.linked, &r.plain] {
        let group = groups.iter().find(|g| g.path == "А/Здесь.md").unwrap();
        let body = v.read(&group.path).unwrap().text;
        assert!(group.hits.len() >= 2);
        for mention in &group.hits {
            let hit = mention.navigation();
            let span = hit.selection_in(&body).unwrap();
            assert_eq!(body[span.clone()], mention.text);
            assert_eq!(body[..span.start].matches('\n').count(), hit.row as usize);
            assert!(hit.selection_in(&format!("{body} ")).is_none());
        }
    }
}

#[test]
fn long_alias_survives_clipped_excerpts_in_notes_and_canvas_cells() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let alias = "Свет".repeat(150);
    fs::write(
        root.join("Цель.md"),
        format!("---\naliases: [{alias}]\n---\n"),
    )
    .unwrap();
    fs::write(root.join("Текст.md"), &alias).unwrap();
    let cell = format!("| Имя | Год |\r\n| --- | --- |\r\n| {alias} | 2025 |");
    let board = serde_json::json!({"nodes":[{"id":"a","type":"text","text":cell,
        "x":0,"y":0,"width":200,"height":120}],"edges":[]})
    .to_string();
    fs::write(root.join("Карта.canvas"), &board).unwrap();
    let vault = Vault::open(root).unwrap();
    let target = vault.read("Цель.md").unwrap();
    let report = vault
        .mentions(&target.path, &Options::default(), || false)
        .unwrap();
    let note = &report
        .plain
        .iter()
        .find(|g| g.path == "Текст.md")
        .unwrap()
        .hits[0];
    assert!(note.clipped() && note.can_link() && !note.in_table());
    let saved = note.navigation();
    assert_eq!(
        vault
            .with_checked_match("Текст.md", &saved, str::to_owned)
            .as_ref(),
        Some(&alias)
    );
    assert_eq!(note.text.chars().count(), 512);
    assert_eq!(
        vault.link_mention(note).unwrap().text,
        format!("[[Цель|{alias}]]")
    );
    let hit = &report
        .plain
        .iter()
        .find(|g| g.path == "Карта.canvas")
        .unwrap()
        .hits[0];
    assert!(
        vault
            .with_checked_match("Текст.md", &saved, str::to_owned)
            .is_none()
    );
    assert!(hit.clipped() && hit.in_table() && hit.can_draft_card());
    let occurrence = hit.navigation();
    assert_eq!(
        vault
            .with_checked_match("Карта.canvas", &occurrence, str::to_owned)
            .as_ref(),
        Some(&alias)
    );
    let markup = vault
        .canvas_mention_markup("Карта.canvas", &target.path, hit, Default::default())
        .unwrap();
    assert_eq!(markup, format!("[[Цель\\|{alias}]]"));
    let (_, card, draft, range) = vault
        .canvas_mention_draft(
            "Карта.canvas",
            &target.path,
            &target.rev,
            hit,
            Default::default(),
            &markup,
        )
        .unwrap();
    assert_eq!(&draft[range], markup);
    assert_eq!(draft, cell.replace("\r\n", "\n").replace(&alias, &markup));
    assert!(vault.plan_card_text(&card, &draft).is_ok());
    assert_eq!(
        fs::read_to_string(root.join("Карта.canvas")).unwrap(),
        board
    );
}

#[test]
fn incoming_repeats_are_exact_and_limited_to_the_loaded_page() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("Цель.md"), "---\naliases: [Свет]\n---\n").unwrap();
    let head = "Свет\n".repeat(vault::mentions::PAGE_SIZE);
    let tail = "Свет, свет. \x60Свет\x60\n\n| Имя | Год |\n| --- | --- |\n| Свет | 2025 |\n";
    fs::write(root.join("Текст.md"), format!("{head}{tail}")).unwrap();
    let v = Vault::open(root).unwrap();
    let options = Options::default();
    let report = v.mentions("Цель.md", &options, || false).unwrap();
    let first = &report.plain[0];
    assert_eq!(first.repeated(0).unwrap().len(), vault::mentions::PAGE_SIZE);
    let request = first.page(true, vault::mentions::PAGE_SIZE).unwrap();
    let next = v
        .mention_page("Цель.md", &options, request, || false)
        .unwrap();
    assert_eq!(next.repeated(2), Some(vec![0, 2]));
    assert!(next.repeated(1).is_none());
    assert!(next.repeated(3).is_none());
    let hits = [next.hits[0].clone(), next.hits[2].clone()];
    v.link_mentions_with(&hits, Default::default()).unwrap();
    let expected = tail
        .replace("Свет,", "[[Цель|Свет]],")
        .replace("| Свет |", "| [[Цель\\|Свет]] |");
    assert_eq!(
        fs::read_to_string(root.join("Текст.md")).unwrap(),
        format!("{head}{expected}")
    );
}

#[test]
fn outgoing_draft_uses_live_offsets_and_cannot_authorize_disk_edits() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let saved = "\u{feff}Свет\r\n";
    fs::write(root.join("Текст.md"), saved).unwrap();
    fs::write(root.join("Цель.md"), "---\naliases: [Свет]\n---\n").unwrap();
    let v = Vault::open(root).unwrap();
    let note = v.read("Текст.md").unwrap();
    let draft = "Свет\n✨ Свет [[Цель]]";
    let search = |rules: &str| {
        v.outgoing_mentions_in(
            &note.path,
            &note.rev,
            rules,
            Some(draft.to_string()),
            || false,
        )
    };
    let results = search("").unwrap();
    assert_eq!(results.items.len(), 2);
    for (target, hit) in &results.items {
        assert_eq!(target, "Цель.md");
        let range = hit.navigation().selection_in(draft).unwrap();
        assert_eq!(&draft[range.clone()], "Свет");
        assert!(hit.navigation().selection_in(&note.text).is_none());
        assert!(hit.can_link_draft());
        let edit = v
            .draft_mention_edit(&note, draft, hit, Default::default())
            .unwrap();
        assert_eq!(edit.range, range);
        assert_eq!(edit.text, "[[Цель|Свет]]");
        assert!(
            v.draft_mention_edit(&note, &format!("{draft}!"), hit, Default::default())
                .is_err()
        );
        assert!(v.mention_preview(&note, hit, Default::default()).is_err());
        assert!(!hit.can_link());
        assert!(
            v.link_mentions_with(std::slice::from_ref(hit), Default::default())
                .is_err()
        );
    }
    assert!(search("Цель.md").unwrap().items.is_empty());
    let first = &results.items[0].1;
    fs::write(root.join("Цель.md"), "changed").unwrap();
    assert!(
        v.draft_mention_edit(&note, draft, first, Default::default())
            .is_err()
    );
    fs::write(root.join("Цель.md"), "---\naliases: [Свет]\n---\n").unwrap();
    assert_eq!(fs::read_to_string(root.join("Текст.md")).unwrap(), saved);
    fs::write(root.join("Текст.md"), "changed").unwrap();
    assert!(search("").is_err());
    assert!(
        v.draft_mention_edit(&note, draft, first, Default::default())
            .is_err()
    );
}

#[test]
fn draft_mention_keeps_table_aliases_and_fenced_examples_separate() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("Текст.md"), "До").unwrap();
    fs::write(root.join("Цель.md"), "---\naliases: [Свет]\n---\n").unwrap();
    let v = Vault::open(root).unwrap();
    let note = v.read("Текст.md").unwrap();
    let draft = "| Имя | Год |\n| --- | --- |\n| Свет | 2025 |\n\n```text\nСвет\n```\n";
    let hits = v
        .outgoing_mentions_in(&note.path, &note.rev, "", Some(draft.into()), || false)
        .unwrap();
    assert_eq!(hits.items.len(), 2);
    assert!(hits.repeated(0).is_none());
    for (i, (_, hit)) in hits.items.iter().enumerate() {
        let edit = v
            .draft_mention_edit(&note, draft, hit, Default::default())
            .unwrap();
        assert_eq!(hit.in_table(), i == 0);
        assert_eq!(hit.in_code_block(), i == 1);
        assert_eq!(
            edit.text,
            if i == 0 {
                "[[Цель\\|Свет]]"
            } else {
                "[[Цель|Свет]]"
            }
        );
        let mut next = draft.to_owned();
        next.replace_range(edit.range, &edit.text);
        assert_eq!(&next[edit.selections[0].0.clone()], edit.text);
    }
    assert_eq!(fs::read_to_string(root.join("Текст.md")).unwrap(), "До");
}

#[test]
fn repeated_mentions_share_one_revision_and_keep_table_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let target = root.join("Цель.md");
    let source = root.join("Текст.md");
    let raw = "\u{feff}---\r\nkey: Свет\r\n---\r\nСвет, свет. `Свет`\r\n\r\n| Имя | Год |\r\n| --- | --- |\r\n| Свет | 2025 |\r\n";
    let header = "---\naliases: [Свет]\n---\n";
    fs::write(&target, header).unwrap();
    fs::write(&source, raw).unwrap();
    let v = Vault::open(root).unwrap();
    let note = v.read("Текст.md").unwrap();
    let suggestions = v
        .outgoing_mentions(&note.path, &note.rev, "", || false)
        .unwrap();
    let indices = suggestions.repeated(0).unwrap();
    assert_eq!(indices, vec![0, 2]);
    assert!(suggestions.repeated(1).is_none());
    let group: Vec<_> = indices
        .iter()
        .map(|&i| suggestions.items[i].1.clone())
        .collect();
    fs::write(&target, "changed").unwrap();
    assert!(v.link_mentions_with(&group, Default::default()).is_err());
    assert_eq!(fs::read_to_string(&source).unwrap(), raw);
    fs::write(&target, header).unwrap();
    v.link_mentions_with(&group, Default::default()).unwrap();
    let expected = raw
        .replace("Свет,", "[[Цель|Свет]],")
        .replace("| Свет |", "| [[Цель\\|Свет]] |");
    assert_eq!(fs::read_to_string(&source).unwrap(), expected);
    assert!(v.link_mentions_with(&group, Default::default()).is_err());
}

#[test]
fn repeated_mentions_exclude_ambiguous_names() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for file in ["A.md", "B.md"] {
        fs::write(root.join(file), "---\naliases: [Свет]\n---\n").unwrap();
    }
    fs::write(root.join("Source.md"), "Свет и Свет").unwrap();
    let v = Vault::open(root).unwrap();
    let note = v.read("Source.md").unwrap();
    let list = v
        .outgoing_mentions(&note.path, &note.rev, "", || false)
        .unwrap();
    assert_eq!(list.items.len(), 4);
    assert!((0..4).all(|i| list.repeated(i).is_none()));
}

#[test]
fn outgoing_alias_collisions_use_the_full_header_and_unicode_simple_folding() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("Source.md"), "ſea, ſea. ΟΣ. \x60ſea\x60").unwrap();
    fs::write(root.join("Sea.md"), "one").unwrap();
    let yaml = format!(
        "\u{feff}---\r\n# {}\r\naliases: [Sea, ος]\r\n---\r\n",
        "a".repeat(70_000)
    );
    fs::write(root.join("Other.md"), &yaml).unwrap();
    let v = Vault::open(root).unwrap();
    let note = v.read("Source.md").unwrap();
    let hits = v
        .outgoing_mentions(&note.path, &note.rev, "", || false)
        .unwrap();
    assert_eq!(hits.skipped, 0);
    assert_eq!(hits.items.len(), 5);
    assert_eq!(hits.alternatives(0), Some(0..2));
    assert!(hits.repeated(0).is_none());
    assert_eq!(hits.items[4].0, "Other.md");
    assert_eq!(&note.text[hits.items[4].1.source_span()], "ΟΣ");
    assert_eq!(fs::read_to_string(root.join("Other.md")).unwrap(), yaml);
}

#[test]
fn unreadable_alias_headers_prevent_batch_links_but_keep_explicit_choices() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("Source.md"), "Sea, Sea.").unwrap();
    fs::write(root.join("Sea.md"), "").unwrap();
    fs::write(root.join("Unknown.md"), "---\naliases: [Sea]\n").unwrap();
    let v = Vault::open(root).unwrap();
    let note = v.read("Source.md").unwrap();
    let hits = v
        .outgoing_mentions(&note.path, &note.rev, "", || false)
        .unwrap();
    assert_eq!(hits.skipped, 1);
    assert_eq!(hits.incomplete_headers, 1);
    assert_eq!(hits.first_incomplete.as_deref(), Some("Unknown.md"));
    assert_eq!(hits.items.len(), 2);
    assert!(hits.repeated(0).is_none());
    assert!(hits.items[0].1.can_link());
}

#[test]
fn outgoing_issues_keep_all_paths_across_pages_and_exclude_filtered_notes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("Source.md"), "Sea, Sea.").unwrap();
    fs::write(root.join("Sea.md"), "").unwrap();
    for i in 0..12 {
        fs::write(
            root.join(format!("Missing{i:02}.md")),
            "---\naliases: [Sea]\n",
        )
        .unwrap();
    }
    let v = Vault::open(root).unwrap();
    let note = v.read("Source.md").unwrap();
    let hits = v
        .outgoing_mentions(&note.path, &note.rev, "Missing11.md", || false)
        .unwrap();
    assert_eq!(hits.skipped, 11);
    assert_eq!(hits.incomplete_headers, 11);
    assert_eq!(hits.first_incomplete.as_deref(), Some("Missing00.md"));
    assert_eq!(hits.incomplete_targets.len(), 11);
    for (i, (path, reason)) in hits.incomplete_targets.iter().enumerate() {
        assert_eq!(path, &format!("Missing{i:02}.md"));
        assert_eq!(reason.code(), "aliasHeader");
    }
    assert_eq!(hits.items.len(), 2);
    assert!(hits.repeated(0).is_none());
    assert_eq!(
        fs::read_to_string(root.join("Source.md")).unwrap(),
        "Sea, Sea."
    );
}

#[test]
fn canvas_backlink_filters_observe_independent_markdown_fields() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Полотно.canvas");
    fs::write(dir.path().join("Маяк.md"), "Цель").unwrap();
    let body = serde_json::json!({"nodes":[
        {"id":"a","x":0,"y":0,"width":200,"height":120,"type":"text",
         "text":"\u{feff}# Alpha\r\n~~~md\r\n#hidden"},
        {"id":"b","x":250,"y":0,"width":200,"height":120,"type":"text",
         "text":"---\r\nstatus: Draft\r\n---\r\nOmega #метка\r\n[[Маяк]] и Маяк"}
    ],"edges":[]})
    .to_string();
    fs::write(&file, &body).unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    for (filter, count) in [
        ("Alpha Omega", 1),
        ("section:(Alpha Omega)", 0),
        ("tag:#метка [[Маяк]]", 1),
        ("tag:#hidden", 0),
        ("[status:Draft]", 1),
    ] {
        let options = Options {
            filter: filter.into(),
            ..Default::default()
        };
        let report = vault.mentions("Маяк.md", &options, || false).unwrap();
        assert_eq!(report.linked.len(), count, "{filter}");
        assert_eq!(report.plain.len(), count, "{filter}");
        assert_eq!(vault.find(filter, 0, false, || false).files, count);
    }
    assert_eq!(fs::read_to_string(file).unwrap(), body);
}

#[test]
fn canonical_mentions_preserve_original_alias_bytes_in_both_directions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let target = "Target.md";
    let source = "Source.md";
    fs::write(
        root.join(target),
        "---\naliases: [Май, Cafe\u{301}, Конец]\n---\n",
    )
    .unwrap();
    let raw = "\u{feff}---\r\nkey: Маи\u{306}\r\n---\r\nÉ 🚀 Маи\u{306}, CAFÉ, Май, Конец.\r\n\x60Маи\u{306}\x60 #Маи\u{306} [[Target|Маи\u{306}]] %% CAFÉ %%\r\n";
    fs::write(root.join(source), raw).unwrap();
    let v = Vault::open(root).unwrap();
    let n = v.read(source).unwrap();
    let incoming = v.mentions(target, &Options::default(), || false).unwrap();
    let outgoing = v.outgoing_mentions(source, &n.rev, "", || false).unwrap();
    let expected = ["Маи\u{306}", "CAFÉ", "Май", "Конец"];
    assert_eq!(incoming.plain.len(), 1);
    assert_eq!(incoming.plain[0].hits.len(), expected.len());
    assert_eq!(outgoing.items.len(), expected.len());
    for (i, label) in expected.iter().enumerate() {
        let (path, hit) = &outgoing.items[i];
        assert_eq!(path, target);
        assert_eq!(hit.source_span(), incoming.plain[0].hits[i].source_span());
        assert_eq!(&n.text[hit.source_span()], *label);
    }
    // Batch operations still require the exact same captured spelling.
    assert!(outgoing.repeated(0).is_none());
    v.link_mention(&outgoing.items[0].1).unwrap();
    assert_eq!(
        fs::read_to_string(root.join(source)).unwrap(),
        raw.replacen("Маи\u{306},", "[[Target|Маи\u{306}]],", 1)
    );
}

#[test]
fn overlapping_aliases_stay_individually_selectable_across_pages() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let text = format!(
        "{}Red Sea Star. Sea Star. Sea Star. Red Seaside.",
        "Red. ".repeat(63)
    );
    fs::write(root.join("Source.md"), &text).unwrap();
    fs::write(
        root.join("A.md"),
        "---\naliases: [Red, Red Sea, Sea Star]\n---\n",
    )
    .unwrap();
    fs::write(root.join("Star.md"), "").unwrap();
    let v = Vault::open(root).unwrap();
    let n = v.read("Source.md").unwrap();
    let hits = v.outgoing_mentions(&n.path, &n.rev, "", || false).unwrap();
    assert_eq!(hits.items[63].1.text, "Red Sea");
    assert_eq!(hits.items[64].1.text, "Sea Star");
    assert_eq!(hits.items[65].1.text, "Star");
    assert_eq!(hits.items.last().unwrap().1.text, "Red");
    for i in 63..=65 {
        assert!(hits.overlapping_occurrence(i));
        assert!(hits.items[i].1.can_link());
        assert!(hits.repeated(i).is_none());
    }
    let options = Options::default();
    let report = v.mentions("A.md", &options, || false).unwrap();
    let first = &report.plain[0];
    assert!(first.hits[63].individual_only());
    let request = first.page(true, 64).unwrap();
    let page = v.mention_page("A.md", &options, request, || false).unwrap();
    assert!(page.hits[0].individual_only());
    assert!(page.repeated(0).is_none());
    assert_eq!(page.repeated(1), Some(vec![1, 2]));
    assert!(
        v.link_mentions_with(&page.hits[..2], Default::default())
            .is_err()
    );
    assert_eq!(fs::read_to_string(root.join("Source.md")).unwrap(), text);
    v.link_mention(&page.hits[0]).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("Source.md")).unwrap(),
        text.replacen("Sea Star", "[[A|Sea Star]]", 1)
    );
}

#[test]
fn footer_pages_require_fresh_sources_and_target() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = "Маяк.md";
    fs::write(root.join(path), "Цель").unwrap();
    let linked = "[[Маяк]]\n".repeat(85);
    fs::write(root.join("Links.md"), &linked).unwrap();
    fs::write(root.join("Plain.md"), "Маяк.\n".repeat(140)).unwrap();
    let v = Vault::open(root).unwrap();
    let target = v.read(path).unwrap();
    let opts = Options::default();
    let report = v.mentions(path, &opts, || false).unwrap();
    let capture = |group: &vault::mentions::Source, plain, offset| {
        let request = group.page(plain, offset).unwrap();
        let page = v.mention_page(path, &opts, request, || false).unwrap();
        Some(page.excerpt_position(&target.rev).unwrap())
    };
    let saved = [
        capture(&report.linked[0], false, 64),
        capture(&report.plain[0], true, 128),
    ];
    let encoded = serde_json::to_string(&saved).unwrap();
    assert!(!encoded.contains("Маяк"));
    let saved = serde_json::from_str(&encoded).unwrap();
    let restore = |report: &vault::mentions::Report| {
        v.restore_mention_pages((path, &target.rev), &opts, report, &saved, || false)
    };
    let [a, b] = restore(&report);
    assert_eq!(a.unwrap().1.offset, 64);
    assert_eq!(b.unwrap().1.offset, 128);
    assert!(
        v.restore_mention_pages((path, &target.rev), &opts, &report, &saved, || true)
            .iter()
            .all(Option::is_none)
    );
    fs::write(root.join("Links.md"), format!("Вводная\n{linked}")).unwrap();
    let [a, b] = restore(&report);
    assert!(a.is_none() && b.is_some());
    let fresh = v.mentions(path, &opts, || false).unwrap();
    let [a, b] = restore(&fresh);
    assert!(a.is_none() && b.is_some());
    fs::write(root.join(path), "Изменённая цель").unwrap();
    assert!(restore(&fresh).iter().all(Option::is_none));
}

#[test]
fn outgoing_code_examples_are_literal_and_never_part_of_a_batch() {
    for markdown in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let source = root.join("Source.md");
        let target = root.join("Target.md");
        let raw = "\u{feff}---\r\nkey: Маяк\r\n---\r\nМаяк. Маяк.\r\n\r\n~~~text\r\n[[Target|Маяк]] [Маяк](Target.md) Маяк!\r\n~~~\r\n\r\n~~~base\r\nМаяк\r\n~~~\r\n";
        fs::write(&source, raw).unwrap();
        fs::write(&target, "---\naliases: [Маяк]\n---\n").unwrap();
        let vault = Vault::open(root).unwrap();
        let note = vault.read("Source.md").unwrap();
        let suggestions = vault
            .outgoing_mentions(&note.path, &note.rev, "", || false)
            .unwrap();
        assert_eq!(suggestions.items.len(), 3);
        assert_eq!(suggestions.repeated(0), Some(vec![0, 1]));
        let hit = &suggestions.items[2].1;
        assert!(hit.in_code_block() && hit.individual_only());
        assert!(suggestions.repeated(2).is_none());
        let format = vault::LinkFormat {
            markdown,
            ..Default::default()
        };
        let markup = vault.mention_preview(&note, hit, format).unwrap();
        let batch = [suggestions.items[0].1.clone(), hit.clone()];
        assert!(vault.link_mentions_with(&batch, format).is_err());
        assert_eq!(fs::read_to_string(&source).unwrap(), raw);
        let saved = vault.link_mention_with(hit, format).unwrap();
        assert_eq!(
            fs::read_to_string(&source).unwrap(),
            raw.replace("Маяк!", &format!("{markup}!"))
        );
        assert!(saved.links.is_empty());
        let after = vault
            .outgoing_mentions(&saved.path, &saved.rev, "", || false)
            .unwrap();
        assert_eq!(after.items.len(), 2);
        assert!(vault.link_mention_with(hit, format).is_err());
    }
}

#[test]
fn expanded_backlinks_preserve_block_boundaries_and_verify_full_paragraphs() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("Source.md");
    let paragraph = format!("{} [[Target]]\ncontinued", "🌿".repeat(1500));
    fs::write(dir.path().join("Target.md"), "Target").unwrap();
    fs::write(
        &source,
        format!("# Heading\n{paragraph}\n# Next\n- one\n- Target here\n- three"),
    )
    .unwrap();
    let canvas = dir.path().join("Cards.canvas");
    let cards = serde_json::json!({"nodes":[
        {"id":"a","x":0,"y":0,"width":200,"height":120,"type":"text","text":"Unrelated"},
        {"id":"b","x":250,"y":0,"width":200,"height":120,"type":"text","text":"# Heading\r\nFirst\r\n[[Target]]"}
    ],"edges":[]});
    fs::write(&canvas, cards.to_string()).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let options = Options {
        expanded: true,
        ..Default::default()
    };
    let report = v.mentions("Target.md", &options, || false).unwrap();
    let note = report
        .linked
        .iter()
        .find(|g| g.path == "Source.md")
        .unwrap();
    let hit = &note.hits[0];
    assert!(hit.context_clipped);
    assert!(!hit.after.contains("# Next"));
    let saved = hit.navigation();
    let full = v
        .with_checked_paragraph(&note.path, &saved, str::to_owned)
        .unwrap();
    assert_eq!(full.trim_end(), paragraph);
    let list = &report
        .plain
        .iter()
        .find(|g| g.path == "Source.md")
        .unwrap()
        .hits[0];
    assert!(!list.before.contains("one") && !list.after.contains("three"));
    let card = report
        .linked
        .iter()
        .find(|g| g.path == "Cards.canvas")
        .unwrap();
    let marked = card.hits[0].navigation();
    assert_eq!(
        v.with_checked_paragraph(&card.path, &marked, str::to_owned)
            .unwrap(),
        "First\n[[Target]]"
    );
    fs::write(source, "Changed [[Target]]").unwrap();
    fs::write(canvas, cards.to_string().replace("First", "Other")).unwrap();
    assert!(
        v.with_checked_paragraph(&note.path, &saved, str::to_owned)
            .is_none()
    );
    assert!(
        v.with_checked_paragraph(&card.path, &marked, str::to_owned)
            .is_none()
    );
}
