use std::fs;
use vault::{
    Exclusions, Vault,
    suggest::{Cache, Choice, Query},
};

fn lab() -> (tempfile::TempDir, Vault) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for folder in ["Архив", "Идеи"] {
        fs::create_dir(dir.join(folder)).unwrap()
    }
    for (name, text) in [
        ("Здесь.md", "# Локально\nПервая строка ^abc-123\n"),
        ("Архив/Маяк.md", "---\naliases: [Свет]\n---\n# Заголовок"),
        (
            "Идеи/Маяк.md",
            "\u{feff}---\r\naliases: [Свет, Лампа]\r\n---\r\n# Восток\r\n## Место\r\nОстров ^island\r\n# Запад\r\n## Место\r\n```\r\n# Запрет\r\nЛожный ^hidden\r\n```",
        ),
        ("Маяк.md", "Обычный"),
        (
            "Идеи/Море.md",
            "---\naliases: [Волна]\n---\nНазвание\n===\n",
        ),
        ("Карта.canvas", "{}"),
        ("Реестр.base", ""),
        ("Вид.png", "synthetic"),
    ] {
        fs::write(dir.join(name), text).unwrap()
    }
    let v = Vault::open(dir).unwrap();
    (temp, v)
}
fn matches(v: &Vault, c: &Cache, draft: &str) -> Vec<Choice> {
    let query = Query::parse(draft, draft.len()).unwrap();
    let result = c.complete(
        v,
        "Здесь.md",
        draft,
        &query,
        &Exclusions::parse("Архив").unwrap(),
        || false,
    );
    for row in &result.choices {
        assert!(row.valid(v, "Здесь.md", draft), "{row:?}")
    }
    result.choices
}

#[test]
fn candidates_aliases_exclusions_and_revision() {
    let (d, v) = lab();
    let c = Cache::default();
    let hits = matches(&v, &c, "🦀 ![[свет");
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].replacement(), "[[Идеи/Маяк|Свет]]");
    assert!(!hits[0].excluded && hits[1].excluded);
    let links = matches(&v, &c, "[[Маяк");
    assert_eq!(links.len(), 3);
    for row in links {
        assert_eq!(v.link_targets("Здесь.md", &row.link), [row.path])
    }
    assert_eq!(matches(&v, &c, "[[Волн")[0].link, "Море|Волна");
    for path in ["Карта.canvas", "Реестр.base", "Вид.png"] {
        assert_eq!(matches(&v, &c, &format!("[[{path}"))[0].link, path)
    }
    fs::write(
        d.path().join("Идеи/Маяк.md"),
        "---\naliases: [Новый]\n---\n",
    )
    .unwrap();
    assert!(!hits[0].valid(&v, "Здесь.md", ""));
    assert_eq!(matches(&v, &c, "[[Свет").len(), 1);
    assert_eq!(matches(&v, &c, "[[новый").len(), 1)
}
#[test]
fn fragments_are_addressable_in_drafts_and_across_files() {
    let (_d, v) = lab();
    let c = Cache::default();
    assert_eq!(matches(&v, &c, "# Черновик\n[[#чер")[0].link, "#Черновик");
    assert_eq!(
        matches(&v, &c, "Текст ^new-id\n[[#^тек")[0].link,
        "#^new-id"
    );
    let headings = matches(&v, &c, "[[Идеи/Маяк#место");
    assert_eq!(headings.len(), 2);
    assert_eq!(headings[0].link, "Идеи/Маяк#Восток#Место");
    assert_eq!(headings[1].link, "Идеи/Маяк#Запад#Место");
    assert_eq!(matches(&v, &c, "[[## назва")[0].link, "Море#Название");
    assert_eq!(matches(&v, &c, "[[^^остр")[0].link, "Идеи/Маяк#^island");
    assert!(matches(&v, &c, "[[## запрет").is_empty());
    assert!(matches(&v, &c, "[[^^hidden").is_empty());
}
#[test]
fn context_and_atomic_range() {
    for raw in [
        "\\[[не",
        "---\nkey: [[a\n---\n",
        "~~~\n[[a\n~~~",
        "    [[a",
        " `[[a`",
        "[[a|п",
        "[[текст|подпись",
        "[[старый]]",
        "[[x\nпродолжение",
    ] {
        let at = raw.find("[[a").map_or(raw.len(), |i| i + 3);
        assert!(Query::parse(raw, at).is_none(), "{raw}")
    }
    let (_d, v) = lab();
    let text = "🦀 ![[Вол|Своя подпись]] дальше";
    let at = text.find('|').unwrap();
    let q = Query::parse(text, at).unwrap();
    let cache = Cache::default();
    let results = cache.complete(&v, "Здесь.md", text, &q, &Default::default(), || false);
    let mut next = text.to_string();
    next.replace_range(q.range.clone(), &results.choices[0].replacement());
    assert_eq!(next, "🦀 ![[Море|Своя подпись]] дальше");
    assert!(
        cache
            .complete(&v, "Здесь.md", text, &q, &Default::default(), || true)
            .choices
            .is_empty()
    )
}

#[test]
fn large_nested_alias_headers_agree_across_lookup_suggestions_and_drafts() {
    let (dir, vault) = lab();
    let path = "Идеи/Море.md";
    let header = format!(
        "\u{feff}---\r\n# {}\r\nmeta: {{color: blue}}\r\naliases:\r\n  - >-\r\n    Тихая\r\n    гавань\r\n...\r\n",
        "x".repeat(70_000)
    );
    let original = format!("{header}# Тело\r\n");
    fs::write(dir.path().join(path), &original).unwrap();
    let cache = Cache::default();
    let rows = matches(&vault, &cache, "[[тихая гав");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].replacement(), "[[Море|Тихая гавань]]");
    assert_eq!(vault.quick("тихая гавань", 0), [path]);
    let index = vault::quick::Index::default();
    let excluded = Exclusions::default();
    let find = |index: &vault::quick::Index, query: &str| {
        let request = vault::quick::Request {
            query,
            recent: &[],
            excluded: &excluded,
            canvas: false,
            bases: false,
            attachments: false,
            offset: 0,
            limit: 10,
        };
        index.find(&vault, &request, true, || false)
    };
    assert_eq!(find(&index, "тихая гавань")[0].path, path);
    let edited = original.replace("Тихая", "Лунная");
    let overlay = index.clone().with_drafts(std::iter::once((
        path.into(),
        vault::quick::saved_alias_prefix(&original).to_owned(),
        vault::quick::alias_prefix(edited.chars()),
    )));
    assert!(find(&overlay, "тихая гавань").is_empty());
    assert_eq!(find(&overlay, "лунная гавань")[0].path, path);
    assert!(find(&index, "лунная гавань").is_empty());
    assert_eq!(fs::read_to_string(dir.path().join(path)).unwrap(), original);
    fs::write(dir.path().join(path), format!("{original}правка")).unwrap();
    assert!(!rows[0].valid(&vault, "Здесь.md", "[[тихая гав"));
}

#[test]
fn alias_unicode_equivalence_keeps_the_first_original_spelling() {
    let (dir, vault) = lab();
    let path = "Идеи/Море.md";
    fs::write(
        dir.path().join(path),
        "---\naliases: [Cafe\u{301}, Café]\n---\n",
    )
    .unwrap();
    let rows = matches(&vault, &Cache::default(), "[[CAFÉ");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].replacement(), "[[Море|Cafe\u{301}]]");
    assert_eq!(vault.quick("CAFÉ", 0), [path]);
    assert_eq!(vault.quick("Cafe\u{301}", 0), [path]);
}

#[test]
fn unsaved_aliases_are_local_to_the_request_and_need_current_yaml_and_revision() {
    let (dir, vault) = lab();
    let cache = Cache::default();
    let from = "Здесь.md";
    let path = "Идеи/Море.md";
    let note = vault.read(path).unwrap();
    let old = matches(&vault, &cache, "[[Волна").pop().unwrap();
    let header = "---\naliases: [Прилив]\n---\n";
    assert!(old.clone().confirm_alias(Some(header)).is_none());
    let overlay = |text: &str| {
        cache.clone().with_alias_drafts(std::iter::once((
            path.to_owned(),
            note.rev.clone(),
            text.to_owned(),
        )))
    };
    let edited = overlay(header);
    let query = "[[Прилив";
    let excluded = Exclusions::default();
    let complete = |cache: &Cache, text: &str| {
        let q = Query::parse(text, text.len()).unwrap();
        cache
            .complete(&vault, from, text, &q, &excluded, || false)
            .choices
    };
    assert!(complete(&edited, "[[Волна").is_empty());
    assert!(complete(&overlay(""), "[[Волна").is_empty());
    assert!(complete(&cache, query).is_empty());
    assert_eq!(complete(&cache, "[[Волна").len(), 1);
    let choice = complete(&edited, query).pop().unwrap();
    assert!(choice.draft_alias());
    assert_eq!(choice.replacement(), "[[Море|Прилив]]");
    assert_eq!(choice.source_revision(), Some(note.rev.as_str()));
    assert!(!choice.valid(&vault, from, query));
    assert!(choice.clone().confirm_alias(None).is_none());
    assert!(choice.clone().confirm_alias(Some("")).is_none());
    let changed = "---\naliases: [Прилив, Отлив]\n---\n";
    assert!(choice.clone().confirm_alias(Some(changed)).is_none());
    let confirmed = choice.confirm_alias(Some(header)).unwrap();
    assert!(confirmed.valid(&vault, from, query));
    let property = Query::property(query).unwrap();
    let hit = edited
        .property_choices(&vault, from, "", &property, &excluded, || false)
        .next()
        .unwrap();
    assert!(hit.draft_alias());
    assert_eq!(hit.replacement(), confirmed.replacement());
    assert_eq!(
        fs::read_to_string(dir.path().join(path)).unwrap(),
        note.text
    );
    fs::write(dir.path().join(path), "external change").unwrap();
    assert!(!confirmed.valid(&vault, from, query));
}

#[test]
fn cross_note_draft_headings_and_blocks_use_the_current_snapshot_only() {
    let (dir, vault) = lab();
    let from = "Здесь.md";
    let path = "Идеи/Море.md";
    let note = vault.read(path).unwrap();
    let text = "# Прилив\n\nСкала ^cliff\n\nСвободный абзац\n";
    let cache = Cache::default();
    let edited = cache.clone().with_document_drafts(std::iter::once((
        path.to_owned(),
        note.rev.clone(),
        move || Some(text.to_owned()),
    )));
    let excluded = Exclusions::default();
    let find = |index: &Cache, source: &str| {
        let q = Query::parse(source, source.len()).unwrap();
        index
            .complete(&vault, from, source, &q, &excluded, || false)
            .choices
    };
    let saved = find(&cache, "[[Море#Назва").pop().unwrap();
    assert!(saved.confirm_fragment(Some(text)).is_none());
    assert!(find(&edited, "[[Море#Назва").is_empty());
    assert!(find(&edited, "[[Море#^свободный").is_empty());
    assert!(find(&cache, "[[Море#Прилив").is_empty());
    for (query, expected) in [
        ("[[Море#Прилив", "Море#Прилив"),
        ("[[##Прилив", "Море#Прилив"),
        ("[[Море#^скала", "Море#^cliff"),
        ("[[^^cliff", "Море#^cliff"),
    ] {
        let hit = find(&edited, query)
            .into_iter()
            .find(|row| row.path == path)
            .unwrap();
        assert_eq!(hit.link, expected);
        assert!(hit.draft_fragment());
        assert!(!hit.draft_alias());
        assert!(!hit.needs_id());
        assert!(!hit.valid(&vault, from, query));
        assert!(hit.clone().confirm_fragment(None).is_none());
        assert!(hit.clone().confirm_fragment(Some("# Правка")).is_none());
        assert!(hit.clone().confirm_alias(Some(text)).is_none());
        let confirmed = hit.confirm_fragment(Some(text)).unwrap();
        assert!(confirmed.valid(&vault, from, query));
        let q = Query::parse(query, query.len()).unwrap();
        let (replacement, marker) = confirmed
            .preview(&vault, from, query, &q, Default::default())
            .unwrap();
        assert_eq!(replacement, format!("[[{expected}]]"));
        assert!(marker.is_none());
    }
    let q = Query::property("[[Море#Прилив").unwrap();
    let hit = edited
        .property_choices(&vault, from, "", &q, &excluded, || false)
        .next()
        .unwrap();
    assert!(hit.draft_fragment());
    assert_eq!(
        fs::read_to_string(dir.path().join(path)).unwrap(),
        note.text
    );
    fs::write(dir.path().join(path), "external change").unwrap();
    assert!(
        !hit.confirm_fragment(Some(text))
            .unwrap()
            .valid(&vault, from, "[[Море#Прилив")
    );
}

#[test]
fn qualified_fragment_lookup_does_not_read_unrelated_drafts_or_fall_back_on_conflict() {
    let (_dir, vault) = lab();
    let query = "[[Море#Назва";
    let blocked = Cache::default().with_document_drafts(
        ["Идеи/Море.md", "Архив/Маяк.md"].into_iter().map(|path| {
            (path.to_owned(), vault.read(path).unwrap().rev, move || {
                assert_eq!(path, "Идеи/Море.md");
                None
            })
        }),
    );
    let q = Query::parse(query, query.len()).unwrap();
    assert!(
        blocked
            .complete(
                &vault,
                "Здесь.md",
                query,
                &q,
                &Exclusions::default(),
                || false
            )
            .choices
            .is_empty()
    );
}

#[test]
fn tag_suggestions_count_other_drafts_and_canvases_without_polluting_disk_cache() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let from = "Source.md";
    fs::write(root.join(from), "#savedSource").unwrap();
    fs::write(root.join("Other.md"), "#old").unwrap();
    fs::write(root.join("Clean.md"), "#city/West #city/West").unwrap();
    let raw = serde_json::json!({
        "nodes": [
            {"type":"text","id":"a","x":0,"y":0,"width":120,"height":120,
             "text":"#city/West %% #secret %%"},
            {"type":"text","id":"b","x":160,"y":0,"width":120,"height":120,
             "text":"#city/West \u{60}#hidden\u{60}"}
        ],
        "edges":[{"id":"e","fromNode":"a","toNode":"b","label":"#Bridge #bridge"}],
        "extra":"#unknown"
    })
    .to_string();
    fs::write(root.join("Map.canvas"), &raw).unwrap();
    let vault = Vault::open(root).unwrap();
    let disk = Cache::default();
    let excluded = Exclusions::default();
    let inline = |index: &Cache, text: &str| {
        let q = Query::editor(text, text.len()).unwrap();
        index
            .complete(&vault, from, text, &q, &excluded, || false)
            .choices
    };
    assert_eq!(inline(&disk, "#ol")[0].link, "#old");
    let overlay = disk.clone().with_document_drafts(std::iter::once((
        "Other.md".into(),
        vault.read("Other.md").unwrap().rev,
        || Some("---\ntags: [City/West]\n---\n#CITY/West #unsaved".to_owned()),
    )));
    let rows = inline(&overlay, "#");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].link.to_lowercase(), "#city/west");
    assert_eq!(rows[0].tag_count, Some(2));
    assert_eq!(rows[0].tag_draft_count, 1);
    assert_eq!(rows[0].tag_canvas_count, 1);
    let bridge = rows
        .iter()
        .find(|r| r.link.eq_ignore_ascii_case("#bridge"))
        .unwrap();
    assert_eq!(bridge.tag_count, Some(0));
    assert_eq!(bridge.tag_canvas_count, 1);
    assert_eq!(inline(&overlay, "#uns")[0].tag_draft_count, 1);
    assert!(inline(&overlay, "#ol").is_empty());
    assert!(inline(&disk, "#uns").is_empty());
    assert_eq!(inline(&disk, "#ol")[0].link, "#old");
    let draft = "---\nmeta: {id: 1}\ntags: [bridge]\n---\n#bodyOnly";
    let query = Query::property_tag("").unwrap();
    let properties = overlay
        .property_choices(&vault, from, draft, &query, &excluded, || false)
        .collect::<Vec<_>>();
    assert!(
        !properties
            .iter()
            .any(|r| r.link.eq_ignore_ascii_case("#bridge"))
    );
    assert!(properties.iter().any(|r| r.link == "#bodyOnly"));
    assert_eq!(properties[0].tag_count, Some(2));
    assert_eq!(properties[0].tag_canvas_count, 1);
    assert_eq!(properties[0].tag_draft_count, 1);
    assert_eq!(fs::read_to_string(root.join("Map.canvas")).unwrap(), raw);
    assert_eq!(fs::read_to_string(root.join("Other.md")).unwrap(), "#old");
}

#[test]
fn canvas_tag_drafts_replace_only_their_own_fields_for_the_matching_revision() {
    use vault::{
        CanvasMatch::{Edge, Node},
        suggest::CanvasTagDraft,
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = "Work.canvas";
    let raw = serde_json::json!({
        "nodes": [
            {"type":"text","id":"a","x":0,"y":0,"width":120,"height":120,"text":"#before #shared"},
            {"type":"text","id":"b","x":160,"y":0,"width":120,"height":120,"text":"#shared"},
            {"type":"group","id":"g","x":320,"y":0,"width":120,"height":120}
        ],
        "edges":[{"id":"e","fromNode":"a","toNode":"b","label":"#oldEdge"}],
        "custom":{"note":"#hidden"}
    })
    .to_string();
    fs::write(root.join(path), &raw).unwrap();
    fs::write(root.join("Source.md"), "").unwrap();
    let vault = Vault::open(root).unwrap();
    let revision = vault.board(path).unwrap().file_revision().to_owned();
    let draft = |target, text: &str| CanvasTagDraft {
        path: path.into(),
        target,
        revision: revision.clone(),
        text: text.into(),
    };
    let cache = Cache::default();
    let tags = |edits: Vec<CanvasTagDraft>| {
        cache
            .clone()
            .with_canvas_tag_drafts(edits.into_iter())
            .complete(
                &vault,
                "Source.md",
                "#",
                &Query::editor("#", 1).unwrap(),
                &Exclusions::default(),
                || false,
            )
            .choices
            .into_iter()
            .map(|c| {
                assert_eq!(c.tag_count, Some(0));
                assert_eq!(c.tag_canvas_count, 1);
                (c.link, c.tag_canvas_draft_count)
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let original = tags(vec![]);
    let replace = draft(Some(Node("a".into())), "#after %% #private %%");
    let edge = draft(Some(Edge("e".into())), "#after #connection");
    let updated = tags(vec![
        replace.clone(),
        edge.clone(),
        draft(Some(Node("g".into())), "#group"),
        draft(Some(Node("absent".into())), "#invalid"),
        draft(None, "---\ntags: [newCard]\n---\n"),
    ]);
    assert_eq!(updated.len(), 5);
    assert_eq!(updated["#shared"], 0);
    for name in ["#after", "#connection", "#group", "#newCard"] {
        assert_eq!(updated[name], 1);
    }
    let conflict = tags(vec![
        replace.clone(),
        draft(Some(Node("a".into())), "#other"),
        edge,
    ]);
    assert_eq!(conflict["#before"], 0);
    assert_eq!(conflict["#connection"], 1);
    assert!(!conflict.contains_key("#other"));
    assert_eq!(
        tags(vec![draft(Some(Node("a".into())), "")]).get("#before"),
        None
    );
    assert_eq!(tags(vec![]), original);
    assert_eq!(fs::read_to_string(root.join(path)).unwrap(), raw);
    fs::write(root.join(path), raw.replace("#before", "#outside")).unwrap();
    let stale = tags(vec![replace]);
    assert_eq!(stale["#outside"], 0);
    assert!(!stale.contains_key("#after"));
}
