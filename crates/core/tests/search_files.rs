use std::fs;
use vault::{
    CanvasMatch, QueryWatch, SearchIndex, SearchPreferences, SearchRequest, Vault, VaultReader,
};
const BOARD: &str = r#"{"nodes":[
{"type":"text","id":"internal-id","x":0,"y":0,"width":200,"height":120,"text":"First\r\nПорт \u043cаяк","extra":"hidden-key"},
{"type":"group","id":"g","x":0,"y":0,"width":300,"height":240,"label":"Залив"},
{"type":"file","id":"f","x":0,"y":0,"width":200,"height":120,"file":"Read.md"},
{"type":"link","id":"l","x":0,"y":0,"width":200,"height":120,"url":"https://example.org/ocean"}],
"edges":[{"id":"e","fromNode":"g","toNode":"f","label":"канал"}]}"#;
fn lab() -> (tempfile::TempDir, Vault) {
    let d = tempfile::Builder::new()
        .prefix("search-")
        .tempdir()
        .unwrap();
    let p = d.path();
    fs::create_dir(p.join("Media")).unwrap();
    for (path, text) in [
        ("A.canvas", BOARD),
        ("Read.md", "OnlyNote"),
        ("Media/Scan.PDF", "SecretContent"),
        ("Media/blob", "SecretContent"),
        ("Media/a.xyz", "SecretContent"),
        ("Media/list.base", "SecretContent"),
        (".hidden", "SecretContent"),
        ("Broken.canvas", "bad json"),
    ] {
        fs::write(p.join(path), text).unwrap()
    }
    let v = Vault::open(p).unwrap();
    (d, v)
}
#[test]
fn local_canvas_backlinks_count_text_and_literal_file_nodes_only() {
    let dir = tempfile::Builder::new()
        .prefix("CKReader-")
        .tempdir()
        .unwrap();
    let board = BOARD.replace("First", "[[Read#Intro]] [[Read|alias]] `[[Read]]`");
    fs::write(dir.path().join("Read.md"), "# Intro").unwrap();
    fs::write(dir.path().join("A.canvas"), board).unwrap();
    let mut reader = VaultReader::open(dir.path()).unwrap();
    let links = reader.local_canvas_backlinks("Read.md").unwrap();
    assert_eq!(links.get("A.canvas"), Some(&3));
    let targets = reader.local_canvas_targets().unwrap();
    assert_eq!(targets.into_iter().collect::<Vec<_>>(), ["Read.md"]);
    assert_eq!(reader.paths().collect::<Vec<_>>(), ["Read.md"]);
    assert!(reader.read("A.canvas").is_err());
    fs::write(dir.path().join("broken.canvas"), "{").unwrap();
    assert!(reader.local_canvas_backlinks("Read.md").is_err());
}

#[test]
fn local_search_is_opt_in_and_keeps_canvas_targets_out_of_the_mcp_index() {
    let (dir, _) = lab();
    let mut reader = VaultReader::open(dir.path()).unwrap();
    let query = vault::NoteQuery::parse("маяк OR канал", false).unwrap();
    let notes = reader.local_search(&query, false, false).unwrap();
    assert_eq!(notes.paths().collect::<Vec<_>>(), ["Read.md"]);
    let search = reader.local_search(&query, true, true).unwrap();
    let result = search.matches("A.canvas", true).unwrap().unwrap();
    let lines = result.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        (
            2,
            "Порт маяк",
            Some(&CanvasMatch::Node("internal-id".into()))
        )
    );
    assert_eq!(lines[1].1, "канал");
    assert_eq!(lines[1].2, Some(&CanvasMatch::Edge("e".into())));
    assert!(search.matches("Broken.canvas", true).unwrap().is_none());
    assert!(!search.paths().any(|p| p.starts_with("Media/")));
    let by_name = vault::NoteQuery::parse("file:Scan.PDF", false).unwrap();
    let search = reader.local_search(&by_name, true, true).unwrap();
    assert!(search.paths().any(|p| p == "Media/Scan.PDF"));
    let pdf = search.matches("Media/Scan.PDF", true).unwrap().unwrap();
    assert!(pdf.lines().next().is_none());
    assert_eq!(
        reader
            .search("file:Scan.PDF OR маяк", 0, false, || false)
            .files,
        0
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("A.canvas")).unwrap(),
        BOARD
    );
}

#[test]
fn projection() {
    let (d, v) = lab();
    let index = SearchIndex::default();
    let watch = QueryWatch::capture(&v, || false).unwrap();
    for (q, id) in [
        ("маяк", "internal-id"),
        ("залив", "g"),
        ("Read.md", "f"),
        ("ocean", "l"),
        ("канал", "e"),
    ] {
        let r = v.find(q, 0, false, || false);
        assert_eq!(
            r,
            index.find_request(&v, SearchRequest::new(q, 0, false), || false, |_| {})
        );
        assert_eq!(r.files, 1, "{q}");
        let hit = &r.groups[0].lines[0];
        assert_eq!(
            hit.canvas,
            Some(if id == "e" {
                CanvasMatch::Edge(id.into())
            } else {
                CanvasMatch::Node(id.into())
            })
        );
    }
    for q in [
        "hidden-key",
        "internal-id",
        "SecretContent",
        "bad json",
        "file:A.canvas OnlyNote",
    ] {
        assert_eq!(v.find(q, 0, false, || false).files, 0, "{q}")
    }
    assert_eq!(
        fs::read_to_string(d.path().join("A.canvas")).unwrap(),
        BOARD
    );
    fs::write(
        d.path().join("A.canvas"),
        BOARD.replace("Залив", "Береговая линия"),
    )
    .unwrap();
    assert!(watch.changed(&v, || false));
    assert!(index.changed(&v));
    assert_eq!(
        index
            .find_request(&v, SearchRequest::block("береговая", 0), || false, |_| {})
            .files,
        1
    );
}
#[test]
fn canvas_jump_uses_current_geometry_and_rejects_replaced_targets() {
    let (dir, v) = lab();
    let path = "A.canvas";
    let file = dir.path().join(path);
    let idx = SearchIndex::default();
    let node = v.find("маяк", 0, false, || false).groups[0].lines[0].clone();
    let edge = idx
        .find_request(&v, SearchRequest::block("канал", 0), || false, |_| {})
        .groups[0]
        .lines[0]
        .clone();
    let (_other, other) = lab();
    assert!(other.board_for_hit(path, &node).is_err());
    fs::write(dir.path().join("Twin.canvas"), BOARD).unwrap();
    let reopened = Vault::open(dir.path()).unwrap();
    assert!(reopened.board_for_hit("Twin.canvas", &edge).is_err());
    let moved = format!(
        "\u{feff}{}",
        BOARD
            .replace("\"x\":0", "\"x\":-375")
            .replace("hidden-key", "unknown-field")
            .replace("\"height\":120", "\"height\":145,\"color\":\"4\"")
    );
    fs::write(&file, &moved).unwrap();
    for hit in [&node, &edge] {
        let board = v.board_for_hit(path, hit).unwrap();
        assert_eq!(board.nodes[board.index["internal-id"]].x, -375);
        assert!(hit.selection_in(&moved).is_none());
    }
    assert_eq!(fs::read(&file).unwrap(), moved.as_bytes());
    for (old, new) in [
        ("Порт", "Форт"),
        ("internal-id", "new-id"),
        ("\"type\":\"group\"", "\"type\":\"text\""),
        ("канал", "канат"),
        ("\"fromNode\":\"g\"", "\"fromNode\":\"l\""),
        ("\"toNode\":\"f\"", "\"toNode\":\"g\""),
        ("\"id\":\"e\"", "\"id\":\"other\""),
        ("ocean", "river"),
        ("Read.md", "Read.md#section"),
    ] {
        let mut changed = BOARD.replace(old, new);
        if old.contains("group") {
            changed = changed.replace("\"label\":\"Залив\"", "\"text\":\"Залив\"");
        }
        assert_ne!(changed, BOARD);
        fs::write(&file, &changed).unwrap();
        v.board(path).unwrap();
        for hit in [&node, &edge] {
            assert!(
                v.board_for_hit(path, hit)
                    .unwrap_err()
                    .contains("повторите поиск"),
                "{old}"
            );
        }
        assert_eq!(fs::read(&file).unwrap(), changed.as_bytes());
    }
    for raw in ["{}", "{"] {
        fs::write(&file, raw).unwrap();
        assert!(v.board_for_hit(path, &node).is_err());
        assert_eq!(fs::read(&file).unwrap(), raw.as_bytes());
    }
    fs::remove_file(&file).unwrap();
    assert!(v.board_for_hit(path, &edge).is_err());
    assert!(!file.exists());
}

#[test]
fn names_and_exclusions() {
    let (d, v) = lab();
    let idx = SearchIndex::default();
    let settings = SearchPreferences {
        excluded: "Media/blob".into(),
        ..Default::default()
    };
    let r = idx.find_request(
        &v,
        SearchRequest::panel("path:Media", 0, false, &settings),
        || false,
        |_| {},
    );
    assert_eq!(
        r.paths,
        ["Media/a.xyz", "Media/list.base", "Media/Scan.PDF"]
    );
    assert_eq!(idx.stats().reads, 0);
    assert!(r.groups.iter().all(|g| g.lines.is_empty()));
    assert_eq!(v.find("file:scan OR OnlyNote", 0, false, || false).files, 2);
    assert_eq!(v.find("file:hidden", 0, false, || false).files, 0);
    assert_eq!(v.find("file:canvas", 0, false, || false).files, 2);
    assert_eq!(v.find("path:media", 0, false, || false).files, 4);
    assert!(v.search_attachment("Media/blob").is_ok());
    assert!(v.search_attachment("../Media/blob").is_err());
    fs::write(d.path().join("Media/new.bin"), [255, 0, 254]).unwrap();
    let next = v.rescan(&[]).unwrap().unwrap();
    assert_eq!(next.find("file:bin", 0, false, || false).files, 1);
}
#[test]
fn reader_stays_markdown_only() {
    let (d, _) = lab();
    let mut reader = VaultReader::open(d.path()).unwrap();
    reader.refresh(|| false).unwrap();
    for q in ["маяк", "file:canvas", "path:Media"] {
        assert_eq!(reader.search(q, 0, false, || false).files, 0)
    }
    assert_eq!(reader.search("OnlyNote", 0, false, || false).files, 1);
}

#[test]
fn canvas_markdown_scopes_end_at_the_field_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let path = "Пример.canvas";
    let card = |id: usize, text: &str| {
        serde_json::json!({
            "type":"text", "id":format!("n{id}"), "x":id*200, "y":0,
            "width":180, "height":140, "text":text
        })
    };
    let mut nodes = vec![
        card(0, "\u{feff}# Alpha\r\n🚦\r\n~~~md\r\n#hidden [[Hidden]]"),
        card(
            1,
            "---\r\nstatus: Draft\r\n---\r\nOmega\r\n- [ ] записать [[Цель]]",
        ),
    ];
    for id in 2..12 {
        nodes.push(card(id, "🚲 Путь\r\n#маяк"));
    }
    let raw = serde_json::to_string(&serde_json::json!({"nodes":nodes, "edges":[]})).unwrap();
    fs::write(dir.path().join(path), &raw).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let index = SearchIndex::default();
    for (query, expected) in [
        ("Alpha Omega", 1),
        ("section:(Alpha Omega)", 0),
        ("content:section:(Alpha Omega)", 0),
        ("block:(Alpha Omega)", 0),
        ("tag:#hidden", 0),
        ("[[Hidden]]", 0),
        ("[[Цель]]", 1),
        ("tag:#маяк [[Цель]]", 1),
        ("tag:#маяк -[[Цель]]", 0),
        ("task-todo:записать", 1),
        ("[status:Draft]", 1),
    ] {
        let r = v.find(query, 0, false, || false);
        assert!(r.error.is_none(), "{query} {:?}", r.error);
        assert_eq!(r.files, expected, "{query}");
        assert_eq!(
            r,
            index.find_request(&v, SearchRequest::new(query, 0, false), || false, |_| {}),
            "{query}"
        );
    }
    let q = "tag:#маяк";
    let r = v.find(q, 0, false, || false);
    assert_eq!(r.total, 10);
    let next = r.groups[0].turn_page(&v, q, false, true, true).unwrap();
    assert_eq!(next.lines.len(), 2);
    for (i, hit) in next.lines.iter().enumerate() {
        let target = hit.canvas.as_ref().unwrap();
        assert_eq!(*target, CanvasMatch::Node(format!("n{}", 10 + i)));
        let (board, range) = v.board_for_hit_with_range(path, hit).unwrap();
        let (_, field) = target.editable_field(&board).unwrap();
        assert_eq!(&field[range.unwrap()], hit.matched.as_str());
    }
    let graph = v.link_index().unwrap();
    let groups = ["section:(Alpha Omega)", "tag:#маяк"].map(|query| vault::graph::Group {
        query: query.to_owned(),
        color: 0xabcdef,
    });
    let selection = graph
        .select(&v, "[[Цель]]", &groups, &Default::default(), || false)
        .unwrap();
    let pos = graph
        .nodes
        .iter()
        .position(|node| node.path == path)
        .unwrap();
    assert_eq!(selection.group_ids[pos], Some(1));
    assert_eq!(fs::read_to_string(dir.path().join(path)).unwrap(), raw);
}

#[test]
fn canvas_tags_agree_across_catalog_graph_and_local_cli() {
    let dir = tempfile::Builder::new()
        .prefix("CKReader-")
        .tempdir()
        .unwrap();
    let root = dir.path();
    let path = "Board.canvas";
    let card = |id: &str, text: &str| serde_json::json!({"id":id,"type":"text","x":0,"y":0,"width":120,"height":120,"text":text});
    let raw=serde_json::json!({
        "nodes":[card("a","~~~md\r\n#hidden"),card("b","---\r\ntags: [City/West]\r\n---\r\n#city/West %% #private %%"),card("c","#City/West")],
        "edges":[{"id":"e","fromNode":"a","toNode":"b","label":"строка\r\n🚦 #Bridge #bridge"}],
        "other":"#ignored"
    }).to_string();
    fs::write(root.join(path), &raw).unwrap();
    fs::write(root.join("Note.md"), "#city/West").unwrap();
    fs::write(root.join("Skip.canvas"), BOARD).unwrap();
    let v = Vault::open(root).unwrap();
    let (mut catalog, watch) = v
        .watched_tags_excluding(vault::Exclusions::parse("Skip.canvas").unwrap(), || false)
        .unwrap();
    let rows = catalog.rows(false, false, &Default::default());
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.iter().find(|r| r.key == "city/west").unwrap().count, 2);
    assert_eq!(v.find("tag:#city", 0, false, || false).files, 2);
    let graph = v.link_index().unwrap();
    let links = graph
        .links
        .iter()
        .filter(|l| graph.nodes[l.from].path == path && l.raw.to_lowercase() == "#city/west")
        .collect::<Vec<_>>();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].source_card().unwrap().0, "b");
    let mut edges = graph
        .links
        .iter()
        .filter(|l| graph.nodes[l.from].path == path && l.raw.eq_ignore_ascii_case("#bridge"));
    let edge = edges.next().unwrap();
    assert!(edges.next().is_none());
    assert!(edge.source_card().is_none() && edge.card_location().is_none());
    let index_of = |link: &vault::graph::Reference| {
        graph
            .links
            .iter()
            .position(|r| std::ptr::eq(r, link))
            .unwrap()
    };
    let city = index_of(links[0]);
    assert_eq!(graph.source_count(city), 3);
    assert_eq!(
        graph.source_at(city, 1).unwrap().source_card().unwrap().0,
        "b"
    );
    assert_eq!(
        graph.source_at(city, 2).unwrap().source_card().unwrap().0,
        "c"
    );
    assert!(graph.source_at(city, 3).is_none());
    let bridge = index_of(edge);
    assert_eq!(graph.source_count(bridge), 2);
    let next = graph.source_at(bridge, 1).unwrap();
    assert_eq!(next.raw, "#bridge");
    assert_eq!(next.source_edge(), edge.source_edge());
    let (row, column, span) = next.canvas_location().unwrap();
    assert_eq!((row, column), (1, 11));
    assert_eq!(&"строка\r\n🚦 #Bridge #bridge"[span], "#bridge");
    let (id, revision) = edge.source_edge().unwrap();
    assert_eq!(id, "e");
    assert_eq!(revision, links[0].source_card().unwrap().1);
    let (row, column, span) = edge.canvas_location().unwrap();
    assert_eq!((row, column), (1, 3));
    assert_eq!(&"строка\r\n🚦 #Bridge #bridge"[span], "#Bridge");
    let mut reader = VaultReader::open(root).unwrap();
    let tags = reader.local_canvas_tags(path).unwrap();
    assert!(tags.contains("city", true) && tags.contains("bridge", false));
    let mut sources = Vec::new();
    reader
        .visit_local_tags(true, |name, tags| {
            if tags.contains("city", true) {
                sources.push(name.to_string());
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(sources, ["Note.md", path]);
    assert!(!reader.paths().any(|name| name == path));
    assert_eq!(fs::read_to_string(root.join(path)).unwrap(), raw);
    fs::write(root.join(path), BOARD).unwrap();
    fs::write(root.join("Skip.canvas"), "invalid").unwrap();
    let delta = watch
        .refresh_after_writes(
            &v,
            &[path.to_owned(), "Skip.canvas".to_owned()].into(),
            || false,
        )
        .unwrap();
    assert!(delta.apply(&mut catalog).1);
    assert_eq!(catalog.skipped, 0);
    let rows = catalog.rows(false, false, &Default::default());
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].key.as_str(), rows[0].count), ("city/west", 1));
}

#[test]
fn graph_reveals_repeated_tag_spans_without_adding_weight() {
    let dir = tempfile::tempdir().unwrap();
    let text = "---\ntags: [City]\n---\n#CITY \x60#city\x60\n#city";
    fs::write(
        dir.path().join("A.md"),
        format!("\u{feff}{}", text.replace('\n', "\r\n")),
    )
    .unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let graph = v.link_index().unwrap();
    assert_eq!(graph.links.len(), 1);
    assert_eq!(graph.source_count(0), 3);
    for (i, (line, expected)) in [(1, "City"), (3, "#CITY"), (4, "#city")]
        .into_iter()
        .enumerate()
    {
        let hit = graph.source_at(0, i).unwrap().source_hit().unwrap();
        assert_eq!(hit.row, line);
        assert_eq!(&text[hit.selection_in(text).unwrap()], expected);
    }
    assert!(graph.source_at(0, 3).is_none());
    assert_eq!(graph.source_count(1), 0);
}
