use std::fs;
use vault::{Exclusions, SearchIndex, SearchPreferences, SearchRequest, Vault, graph::Options};

#[test]
fn shared_filters_before_counting_and_paging() {
    let dir = tempfile::tempdir().unwrap();
    let raw = "Архив/; Одна.md; /^(Б|В)[0-9]+\\.md$/";
    let rules = Exclusions::parse(raw).unwrap();
    for folder in ["Архив/Год", "Архивы"] {
        fs::create_dir_all(dir.path().join(folder)).unwrap()
    }
    for path in [
        "Архив/Год/Тест.md",
        "Архивы/Тест.md",
        "Б2.md",
        "В31.md",
        "Одна.md",
        "Я.md",
    ] {
        fs::write(
            dir.path().join(path),
            "---\naliases: [Пример]\n---\nМаяк [[Одна]]",
        )
        .unwrap()
    }
    let v = Vault::open(dir.path()).unwrap();
    let prefs = SearchPreferences {
        excluded: raw.into(),
        ..Default::default()
    };
    let engine = SearchIndex::default();
    for request in [
        SearchRequest::panel("маяк", 1, false, &prefs),
        SearchRequest {
            excluded: raw,
            ..SearchRequest::block("маяк", 1)
        },
    ] {
        // A nonzero relevance page verifies each displayed revision with
        // one additional read. Excluded files must not enter either pass.
        let verify = request.order == Some(vault::SearchOrder::Relevance);
        let r = engine.find_request(&v, request, || false, |_| {});
        assert_eq!((r.total, r.files, r.groups.len()), (2, 2, 1));
        assert_eq!(r.groups[0].path, "Я.md");
        assert_eq!(engine.stats().reads, 2 + usize::from(verify));
    }
    assert_eq!(v.find("маяк", 0, false, || false).files, 6);
    for term in ["", "Пример"] {
        let paths = (0..3)
            .flat_map(|i| v.quick_filtered(term, i * 2, 2, (true, true), &rules, || false))
            .collect::<Vec<_>>();
        assert_eq!(paths.len(), 6);
        assert!(paths[..2].iter().all(|p| !rules.matches(p)));
        assert!(paths[2..].iter().all(|p| rules.matches(p)));
    }
    let graph = v.link_index().unwrap();
    let layout = graph.layout_filtered(&Options::default(), &rules, || false);
    assert_eq!(layout.nodes.len(), 2);
    assert!(layout.edges.is_empty());
    assert!(
        graph
            .layout_filtered(
                &Options {
                    local: Some("Одна.md".into()),
                    ..Default::default()
                },
                &rules,
                || false
            )
            .nodes
            .is_empty()
    );
    assert!(v.read("Одна.md").is_ok())
}

#[test]
fn reject_invalid_paths_and_patterns() {
    for s in [
        "../заметки",
        "X:/data",
        "/tmp",
        "/[/",
        "/(/",
        "А//Б",
        "в\\папке",
        "//",
    ] {
        assert!(Exclusions::parse(s).is_err(), "{s}")
    }
    assert!(Exclusions::parse("  ; ").unwrap().is_empty())
}
