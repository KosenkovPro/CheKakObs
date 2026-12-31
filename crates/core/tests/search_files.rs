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
