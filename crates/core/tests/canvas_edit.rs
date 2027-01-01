use std::fs;
use vault::Vault;
const PATH: &str = "Карта.canvas";
const RAW: &str = r#"{"custom":{"text":"A\r\nB","x":[true,null,1.00]},
"nodes":[{"id":"a","x":1,"y":1,"width":200,"height":120,"type":"text","text":"A\r\nB"},
{"id":"b","type":"text","x":2,"y":3,"width":12,"height":12,"te\u0078t" : "A\r\nB","extension": {"text":"A\r\nB"}}],
"edges":[{"id":"e","fromNode":"a","toNode":"b","future":1e5}]}"#;

#[test]
fn paste_counts_copied_fields_and_keeps_raw_json_until_reviewed() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(PATH);
    fs::write(&file, RAW).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let board = v.board(PATH).unwrap();
    let member = format!(r#""plugin"  : [1.00, "{}"]"#, "📝".repeat(1500));
    let clip = format!(
        r#"{{"nodes":[{{"id":"src","type":"text","text":"x","x":0,"y":0,"width":200,"height":120,{member}}}],"edges":[]}}"#
    );
    let plan = v
        .plan_canvas_paste(PATH, board.file_revision(), &clip, 600, 400)
        .unwrap();
    assert_eq!(plan.preserved_fields(), 3);
    assert_eq!(plan.copied_fields(), 1);
    assert_eq!(plan.removed_fields(), 0);
    let mut copy = String::new();
    for page in 0..plan.field_pages() {
        for (index, action, start, part, more) in plan.field_page(page) {
            if action == "copied" {
                assert_eq!(index, 3);
                assert_eq!(start, copy.len());
                copy.push_str(part);
                assert_eq!(more, copy.len() < plan.fields()[index].len());
            }
        }
    }
    assert!(copy.ends_with(&member));
    assert!(v.apply_card(&plan, false).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), RAW);
    v.apply_card(&plan, true).unwrap();
    assert!(fs::read_to_string(&file).unwrap().contains(&member));
}

#[test]
fn edit_one_token_with_bom_crlf_and_unknown_fields() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(PATH);
    let raw = format!("\u{feff}{}\r\n", RAW.replace('\n', "\r\n"));
    fs::write(&file, &raw).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let draft = v.board(PATH).unwrap().card_draft(PATH, "b").unwrap();
    assert!(v.plan_card_text(&draft, "A\nB").is_err());
    let text = "[[Маяк]]\n\"привет\" \\ ☃";
    let p = v.plan_card_text(&draft, text).unwrap();
    assert_eq!(p.fields().len(), 3);
    assert!(p.fields()[0].contains("1.00"));
    assert!(p.fields()[1].contains("extension"));
    assert!(p.fields()[2].contains("1e5"));
    assert!(v.apply_card_text(&p, false).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    fs::write(&file, format!("{raw} ")).unwrap();
    assert!(v.plan_card_text(&draft, text).is_err());
    assert!(v.apply_card_text(&p, true).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), format!("{raw} "));
    fs::write(&file, &raw).unwrap();
    v.apply_card_text(&p, true).unwrap();
    assert_eq!(p.token(), r#""[[Маяк]]\r\n\"привет\" \\ ☃""#);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        raw.replace(r#": "A\r\nB""#, &format!(": {}", p.token()))
    );
    assert!(v.apply_card_text(&p, true).is_err());
}

#[test]
fn duplicate_keys_and_ambiguous_line_endings_block_writes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(PATH);
    for raw in [
        RAW.replace("1.00]", r#"1.00],"\u0078":42"#),
        RAW.replace(r#""future":1e5"#, r#""future":2,"future":1e5"#),
        RAW.replace(r#""extension":"#, r#""extension":2,"extension":"#),
        RAW.replace(r#"A\r\nB"#, r#"A\r\nB\nC"#),
    ] {
        fs::write(&file, &raw).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let draft = v.board(PATH).unwrap().card_draft(PATH, "b").unwrap();
        assert!(v.plan_card_text(&draft, "Новое").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    }
}

#[test]
fn geometry_changes_only_selected_numbers_in_any_order() {
    use vault::board::Geometry;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(PATH);
    let source = r#"{"x":50,"nodes":[{"width":16,"y":0,"x":50,"type":"text","id":"a","text":"x","height":32},{"type":"file","width":16,"id":"b","file":"A.md","future":{"x":50},"height":32,"y":0,"\u0078":50}],"edges":[{"id":"e","fromNode":"a","toNode":"b","width":16}]}"#;
    let raw = format!("\u{feff}{source}\r\n");
    fs::write(&file, &raw).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let board = v.board(PATH).unwrap();
    assert!(board.card_draft(PATH, "b").is_none());
    let d = board.geometry_draft(PATH, "b").unwrap();
    let old = d.geometry();
    for invalid in [
        old,
        Geometry {
            x: 8_000_001,
            ..old
        },
        Geometry { y: i32::MIN, ..old },
        Geometry { height: 0, ..old },
        Geometry {
            width: 1_000_001,
            ..old
        },
    ] {
        assert!(v.plan_card_geometry(&d, invalid).is_err());
    }
    let next = Geometry {
        x: -123,
        y: 457,
        width: 240,
        height: 100,
    };
    let plan = v.plan_card_geometry(&d, next).unwrap();
    assert_eq!(plan.fields().len(), 3);
    assert!(v.apply_card(&plan, false).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    fs::write(&file, format!("{raw} ")).unwrap();
    assert!(v.apply_card(&plan, true).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), format!("{raw} "));
    fs::write(&file, &raw).unwrap();
    v.apply_card(&plan, true).unwrap();
    let expected = raw
        .replace(r#""width":16,"id":"b""#, r#""width":240,"id":"b""#)
        .replace(
            r#""height":32,"y":0,"\u0078":50"#,
            r#""height":100,"y":457,"\u0078":-123"#,
        );
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    assert_eq!(
        v.board(PATH)
            .unwrap()
            .geometry_draft(PATH, "b")
            .unwrap()
            .geometry(),
        next
    );
    assert!(v.plan_card_geometry(&d, next).is_err());
}

#[test]
fn nested_group_moves_once_including_boundaries_but_not_partial_intersections() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(PATH);
    let source = r#"{"future":{"x":-10},"nodes":[
{"id":"leaf","type":"text","x":-10,"y":1,"width":20,"height":10,"text":"Порт","extra":{"x":-10}},
{"id":"frame","type":"group","x":-10,"y":0,"width":120,"height":100,"label":"Рамка"},
{"id":"inner","type":"group","x":-10,"y":1,"width":60,"height":60},
{"id":"edge","type":"link","url":"https://example.org","x":100,"y":90,"width":10,"height":10},
{"id":"partial","type":"file","file":"A.md","x":100,"y":90,"width":11,"height":10},
{"id":"outside","type":"file","file":"B.md","x":110,"y":5,"width":10,"height":10}],
"edges":[{"id":"a","fromNode":"leaf","toNode":"partial","x":100}]}"#;
    let original = format!("\u{feff}{}\r\n", source.replace('\n', "\r\n"));
    fs::write(&file, &original).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let board = v.board(PATH).unwrap();
    let draft = board.geometry_draft(PATH, "frame").unwrap();
    let plan = v.plan_card_geometry(&draft, draft.moved(23, -7)).unwrap();
    assert_eq!(plan.fields().len(), 3);
    assert!(plan.token().contains("Дополнительно перемещаются · 3"));
    assert!(!plan.token().contains("partial"));
    assert!(v.apply_card(&plan, false).is_err());
    let mut resized = draft.geometry();
    resized.width = 60;
    let resize = v.plan_card_geometry(&draft, resized).unwrap();
    v.apply_card(&resize, true).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        original.replace(r#""width":120"#, r#""width":60"#)
    );
    assert!(v.apply_card(&plan, true).is_err());
    fs::write(&file, &original).unwrap();
    v.apply_card(&plan, true).unwrap();
    let expected = original
        .replace(r#""x":-10,"y":1"#, r#""x":13,"y":-6"#)
        .replace(r#""x":-10,"y":0"#, r#""x":13,"y":-7"#)
        .replace(
            r#""x":100,"y":90,"width":10"#,
            r#""x":123,"y":83,"width":10"#,
        );
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    let clipped = draft.moved(i32::MAX, i32::MAX);
    assert_eq!((clipped.x, clipped.y), (7_999_890, 7_999_910));
    fs::write(&file, &original).unwrap();
    let mut invalid = clipped;
    invalid.x += 1;
    assert!(v.plan_card_geometry(&draft, invalid).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    let plan = v.plan_card_geometry(&draft, clipped).unwrap();
    v.apply_card(&plan, true).unwrap();
    let edge = v
        .board(PATH)
        .unwrap()
        .geometry_draft(PATH, "edge")
        .unwrap()
        .geometry();
    assert_eq!((edge.x, edge.y), (8_000_000, 8_000_000));
}

#[test]
fn label_insert_and_rename_preserve_unknown_values_and_layout() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(PATH);
    let source = "{\"nodes\":[{\"id\":\"g\",\"type\":\"group\",\"x\":0,\"y\":1,\"width\":80,\"height\":90,\"future\":{\"label\":\"A\"}\r\n  }]}";
    fs::write(&file, source).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let rename = |text: &str| {
        let draft = v.board(PATH).unwrap().card_draft(PATH, "g").unwrap();
        assert!(draft.is_group());
        v.plan_card_text(&draft, text)
    };
    assert!(rename("A\nB").is_err());
    let insert = rename("A").unwrap();
    assert_eq!(insert.fields().len(), 1);
    v.apply_card(&insert, true).unwrap();
    let expected = source.replace("\r\n", ",\"label\":\"A\"\r\n");
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    assert!(rename("A").is_err());
    let update = rename("Б \"1\"").unwrap();
    v.apply_card(&update, true).unwrap();
    assert_eq!(
        fs::read_to_string(file).unwrap(),
        expected.replace("\"A\"\r\n", "\"Б \\\"1\\\"\"\r\n")
    );
}

#[test]
fn edge_labels_are_bound_to_edge_id_and_revision() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(PATH);
    let source = r#"{"edges":[{"id":"e","fromNode":"a","toNode":"b","future":{"label":"A"}},{"id":"f","fromNode":"a","toNode":"b","label":"A"}],"nodes":[{"id":"a","type":"group","x":0,"y":1,"width":80,"height":90,"label":"A"},{"id":"b","type":"text","x":180,"y":1,"width":80,"height":90,"text":"A"}]}"#;
    fs::write(&file, source).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let draft = v.board(PATH).unwrap().edge_draft(PATH, "e").unwrap();
    let plan = v.plan_edge_label(&draft, "A").unwrap();
    assert_eq!(plan.fields().len(), 1);
    assert!(v.apply_card(&plan, false).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    v.apply_card(&plan, true).unwrap();
    assert!(v.plan_edge_label(&draft, "B").is_err());
    let expected = source.replace(
        r#""future":{"label":"A"}"#,
        r#""future":{"label":"A"},"label":"A""#,
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    let draft = v.board(PATH).unwrap().edge_draft(PATH, "f").unwrap();
    assert!(v.plan_edge_label(&draft, "X\nY").is_err());
    let plan = v.plan_edge_label(&draft, "").unwrap();
    v.apply_card(&plan, true).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        expected.replace(r#""label":"A"}],"nodes""#, r#""label":""}],"nodes""#)
    );
}

#[test]
fn connect_and_redirect_preserve_unknown_fields_and_check_revision() {
    use vault::board::Side::*;
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(PATH);
    let nodes = r#""nodes":[{"id":"a","type":"text","text":"А","x":0,"y":1,"width":20,"height":40},{"id":"b","type":"text","text":"Б","x":80,"y":1,"width":20,"height":40},{"id":"c","type":"text","text":"В","x":160,"y":1,"width":20,"height":40}]"#;
    let edge = r#"{"id":"e","fromNode":"a","to\u004eode":"b","label":"A","fromSide":"right","future":{"toNode":"b","num":1.00}}"#;
    for suffix in [
        String::new(),
        ",\"edges\":[  ]".into(),
        format!(",\"edges\":[{edge}\r\n]"),
    ] {
        let raw = format!("\u{feff}{{{nodes}{suffix}\r\n}}\r\n");
        fs::write(&file, &raw).unwrap();
        let v = Vault::open(d.path()).unwrap();
        let b = v.board(PATH).unwrap();
        assert!(b.connect(PATH, ("missing", Right), ("a", Left)).is_err());
        let draft = b.connect(PATH, ("b", Right), ("c", Top)).unwrap();
        let plan = v.plan_connection(&draft).unwrap();
        assert!(v.apply_card(&plan, false).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), raw);
        v.apply_card(&plan, true).unwrap();
        let added = v.board(PATH).unwrap();
        let link = added.edges.last().unwrap();
        assert_eq!(link.id, draft.id());
        assert_eq!((link.from_side, link.to_side), (Some(Right), Some(Top)));
        assert_eq!((&*link.from_node, &*link.to_node), ("b", "c"));
        assert!(v.apply_card(&plan, true).is_err());
        assert!(v.plan_connection(&draft).is_err());
        let result = fs::read_to_string(&file).unwrap();
        let inserted = if suffix.is_empty() {
            format!(",\"edges\":[{}]", plan.token())
        } else if b.edges.is_empty() {
            plan.token().to_owned()
        } else {
            format!(",{}", plan.token())
        };
        assert_eq!(result.replacen(&inserted, "", 1), raw);
        if !b.edges.is_empty() {
            let redirect = added.redirect(PATH, "e", false, "c", Bottom).unwrap();
            let patch = v.plan_connection(&redirect).unwrap();
            assert_eq!(patch.fields().len(), 1);
            v.apply_card(&patch, true).unwrap();
            let expected = result
                .replace(r#""to\u004eode":"b""#, r#""to\u004eode":"c""#)
                .replace("1.00}}", "1.00},\"toSide\":\"bottom\"}");
            assert_eq!(fs::read_to_string(&file).unwrap(), expected);
            let fresh = v.board(PATH).unwrap();
            let change = fresh.redirect(PATH, "e", true, "b", Top).unwrap();
            let patch = v.plan_connection(&change).unwrap();
            v.apply_card(&patch, true).unwrap();
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                expected
                    .replacen("\"fromNode\":\"a\"", "\"fromNode\":\"b\"", 1)
                    .replacen("\"right\"", "\"top\"", 1)
            );
        }
    }
}

#[test]
fn create_all_kinds_and_remove_without_rewriting_the_document() {
    use vault::board::{Geometry, NewCard::*};
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(PATH);
    fs::write(d.path().join("А.md"), "Текст").unwrap();
    for raw in [
        "{}",
        "{\r\n  \"other\":1.00\r\n}",
        "\u{feff}{\"nodes\":[  ],\"edges\":[]}\r\n",
    ] {
        fs::write(&file, raw).unwrap();
        let v = Vault::open(d.path()).unwrap();
        for (kind, input) in [
            (Text, "# Привет\n🌊"),
            (File, "А.md"),
            (Link, "https://example.net/"),
            (Group, "Рамка"),
        ] {
            let board = v.board(PATH).unwrap();
            let draft = board
                .new_card(
                    PATH,
                    Geometry {
                        x: -45,
                        y: 88,
                        width: 260,
                        height: 120,
                    },
                )
                .unwrap();
            assert!(v.plan_new_card(&draft, File, "../А.md").is_err());
            assert!(v.plan_new_card(&draft, File, PATH).is_err());
            assert!(v.plan_new_card(&draft, Link, "javascript:void(0)").is_err());
            let plan = v.plan_new_card(&draft, kind, input).unwrap();
            let before = fs::read_to_string(&file).unwrap();
            assert!(v.apply_card(&plan, false).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), before);
            v.apply_card(&plan, true).unwrap();
            assert!(v.apply_card(&plan, true).is_err());
            let board = v.board(PATH).unwrap();
            assert_eq!(board.nodes[0].id, draft.id());
            let removed = board.remove_object(PATH, draft.id(), false).unwrap();
            let delete = v.plan_remove_object(&removed).unwrap();
            assert!(delete.token().contains(draft.id()));
            v.apply_card(&delete, true).unwrap();
            assert!(v.board(PATH).unwrap().nodes.is_empty());
            if before.contains("\"nodes\"") {
                assert_eq!(fs::read_to_string(&file).unwrap(), before)
            }
        }
        assert_eq!(fs::read_to_string(d.path().join("А.md")).unwrap(), "Текст");
    }
}
#[test]
fn deletion_removes_incident_edges_once_and_keeps_unrelated_bytes() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(PATH);
    let node = |id: &str| {
        format!(
            r#"{{"id":"{id}","type":"group","x":0,"y":0,"width":200,"height":120,"custom":1.00}}"#
        )
    };
    let edge = |id: &str, a: &str, b: &str| {
        format!(r#"{{"id":"{id}","fromNode":"{a}","toNode":"{b}","extra":false}}"#)
    };
    let [a, b, c] = ["a", "b", "c"].map(node);
    let keep = edge("b", "a", "c");
    let last = edge("last", "c", "a");
    let raw = format!(
        "\u{feff}{{\"nodes\":[{a}, {b}, {c}],\"edges\":[{}, {keep}, {}, {}, {last}, {}]}}\r\n",
        edge("first", "a", "b"),
        edge("loop", "b", "b"),
        edge("out", "b", "c"),
        edge("end", "c", "b")
    );
    fs::write(&file, &raw).unwrap();
    let v = Vault::open(d.path()).unwrap();
    let board = v.board(PATH).unwrap();
    let remove = board.remove_object(PATH, "b", false).unwrap();
    let plan = v.plan_remove_object(&remove).unwrap();
    assert_eq!(plan.token().matches("edges[").count(), 4);
    assert_eq!(plan.fields().len(), 9);
    assert_eq!(plan.removed_fields(), 5);
    assert_eq!(plan.preserved_fields(), 4);
    assert_eq!(plan.copied_fields(), 0);
    assert!(v.apply_card(&plan, false).is_err());
    fs::write(&file, format!("{raw} ")).unwrap();
    assert!(v.apply_card(&plan, true).is_err());
    fs::write(&file, &raw).unwrap();
    v.apply_card(&plan, true).unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        format!("\u{feff}{{\"nodes\":[{a} , {c}],\"edges\":[ {keep}  , {last} ]}}\r\n")
    );
    let edge = v
        .board(PATH)
        .unwrap()
        .remove_object(PATH, "b", true)
        .unwrap();
    v.apply_card(&v.plan_remove_object(&edge).unwrap(), true)
        .unwrap();
    assert_eq!(
        fs::read_to_string(file).unwrap(),
        format!("\u{feff}{{\"nodes\":[{a} , {c}],\"edges\":[    {last} ]}}\r\n")
    );
}

#[test]
fn blank_canvas_never_replaces_files_or_enters_note_index() {
    let dir = tempfile::tempdir().unwrap();
    let mut v = Vault::open(dir.path()).unwrap();
    fs::write(dir.path().join(PATH), RAW).unwrap();
    for invalid in [
        PATH,
        "../a.canvas",
        ".obsidian/a.canvas",
        "a.md",
        "missing/a.canvas",
    ] {
        assert!(v.create_canvas(invalid).is_err());
    }
    assert_eq!(fs::read_to_string(dir.path().join(PATH)).unwrap(), RAW);
    v.create_folder("Планы").unwrap();
    let name = "Планы/Море.CANVAS";
    v.create_canvas(name).unwrap();
    assert!(v.is_board(name));
    assert!(v.board(name).unwrap().nodes.is_empty());
    assert!(v.create_canvas(name).is_err());
    assert!(Vault::open(dir.path()).unwrap().is_board(name));
}

#[test]
fn style_color_reset_preserves_neighbors_arrows_and_extensions() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(PATH);
    let bare = r#""id":"a","fromNode":"a","toNode":"b","extra":1.00"#;
    for edge in [
        format!(r#""color":"1", {bare}"#),
        bare.replace(r#""fromNode""#, r#""co\u006cor" : "1","fromNode""#),
        format!(r#"{bare}, "color":"1""#),
    ] {
        let raw = format!(
            "\u{feff}{}\r\n",
            RAW.replace(
                r#""id":"e","fromNode":"a","toNode":"b","future":1e5"#,
                &edge
            )
        );
        fs::write(&file, &raw).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let board = v.board(PATH).unwrap();
        let style = board.style_draft(PATH, "a", true).unwrap();
        assert_eq!(style.arrows(), Some([false, true]));
        let plan = v.plan_style(&style, "", Some([true, false])).unwrap();
        assert!(plan.fields().iter().any(|f| f.contains("1.00")));
        assert!(v.apply_card(&plan, false).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), raw);
        v.apply_card(&plan, true).unwrap();
        let cleaned = edge
            .replace(r#""color":"1","#, "")
            .replace(r#""co\u006cor" : "1","#, "")
            .replace(r#", "color":"1""#, " ");
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            raw.replace(
                &edge,
                &format!(r#"{cleaned},"fromEnd":"arrow","toEnd":"none""#)
            )
        );
        assert!(v.apply_card(&plan, true).is_err());
        let style = v.board(PATH).unwrap().style_draft(PATH, "a", true).unwrap();
        let plan = v.plan_style(&style, "6", Some([false, true])).unwrap();
        v.apply_card(&plan, true).unwrap();
        let board = v.board(PATH).unwrap();
        assert_eq!(board.edges[0].color.as_deref(), Some("6"));
        assert!(board.nodes[0].color.is_none());
        assert_eq!(
            board.style_draft(PATH, "a", true).unwrap().arrows(),
            Some([false, true])
        );
    }
}
#[test]
fn node_palette_and_hex_only_change_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(PATH);
    fs::write(&file, RAW).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let style = || {
        v.board(PATH)
            .unwrap()
            .style_draft(PATH, "b", false)
            .unwrap()
    };
    for bad in ["", "7", "0", "#ABC", "#+AAAAA", "#11223344", "red"] {
        assert!(v.plan_style(&style(), bad, None).is_err());
    }
    for value in ["1", "2", "3", "4", "5", "6", "#a1BC23", ""] {
        let plan = v.plan_style(&style(), value, None).unwrap();
        v.apply_card(&plan, true).unwrap();
        assert_eq!(style().color(), value);
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), RAW);
}

const GROUP_FIELDS: &str = r#""id":"g","type":"group","x":0,"y":0,"width":200,"height":120,"extra":{"background":"old","n":1.00}"#;
const IMAGE: &str = "Медиа/Фон #1.svg";
const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><circle cx="32" cy="32" r="20" fill="blue"/></svg>"#;
#[test]
fn group_background_rechecks_image_revision_and_keeps_other_bytes() {
    use vault::board::BackgroundMode::*;
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(PATH);
    fs::create_dir(d.path().join("Медиа")).unwrap();
    fs::write(d.path().join(IMAGE), SVG).unwrap();
    fs::write(d.path().join("Фон.md"), "Текст").unwrap();
    let raw = format!("\u{feff}{{\"nodes\":[{{{GROUP_FIELDS}}}],\r\n\"extra\":1e5}}\r\n");
    fs::write(&file, &raw).unwrap();
    let v = Vault::open(d.path()).unwrap();
    assert_eq!(v.image_choices("ФОН"), [IMAGE]);
    let draft = || v.board(PATH).unwrap().background_draft(PATH, "g").unwrap();
    for invalid in [
        "Фон.md",
        "https://example.com/a.png",
        "Фон #1.svg",
        "../Медиа/Фон #1.svg",
        "",
    ] {
        assert!(v.plan_background(&draft(), invalid, Cover).is_err());
    }
    let (plan, bytes) = v.plan_background(&draft(), IMAGE, Ratio).unwrap();
    assert_eq!(bytes.unwrap(), SVG.as_bytes());
    assert_eq!(plan.fields().len(), 2);
    assert!(v.apply_card(&plan, false).is_err());
    fs::write(d.path().join(IMAGE), SVG.replace("blue", "lime")).unwrap();
    assert!(v.apply_card(&plan, true).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    for mode in [Ratio, Repeat, Cover] {
        let (plan, _) = v.plan_background(&draft(), IMAGE, mode).unwrap();
        v.apply_card(&plan, true).unwrap();
        let wanted = raw.replace(
            GROUP_FIELDS,
            &format!(
                r#"{GROUP_FIELDS},"background":"{IMAGE}","backgroundStyle":"{}""#,
                mode.key()
            ),
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), wanted);
        assert!(v.apply_card(&plan, true).is_err());
    }
    let (plan, bytes) = v.plan_background(&draft(), "", Cover).unwrap();
    assert!(bytes.is_none());
    v.apply_card(&plan, true).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    assert_eq!(
        fs::read_to_string(d.path().join(IMAGE)).unwrap(),
        SVG.replace("blue", "lime")
    );
}
#[test]
fn background_removal_handles_adjacent_escaped_and_unknown_fields() {
    use vault::board::BackgroundMode::Cover;
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join(PATH);
    let bg = r#""back\u0067round":"missing.jpg""#;
    let style = r#""backgroundStyle":"repeat""#;
    let wrap = |fields: &str| format!(r#"{{"nodes":[{{{fields}}}]}}"#);
    for fields in [
        format!("{bg},{style},{GROUP_FIELDS}"),
        format!("{style},{GROUP_FIELDS},{bg}"),
        format!("{GROUP_FIELDS},{style},{bg}"),
        format!("{GROUP_FIELDS},{bg}"),
    ] {
        fs::write(&file, wrap(&fields)).unwrap();
        let v = Vault::open(d.path()).unwrap();
        let draft = v.board(PATH).unwrap().background_draft(PATH, "g").unwrap();
        let (plan, _) = v.plan_background(&draft, "", Cover).unwrap();
        v.apply_card(&plan, true).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), wrap(GROUP_FIELDS));
    }
    for bad in [
        r#""backgroundStyle":"future""#,
        r#""background":null"#,
        r#""backgroundStyle":null"#,
    ] {
        let raw = wrap(&format!("{GROUP_FIELDS},{bad}"));
        fs::write(&file, &raw).unwrap();
        let v = Vault::open(d.path()).unwrap();
        let draft = v.board(PATH).unwrap().background_draft(PATH, "g").unwrap();
        assert!(v.plan_background(&draft, "", Cover).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    }
}

#[test]
fn canvas_image_export_requires_current_revision_and_new_external_file() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let source = dir.path().join(PATH);
    fs::write(&source, RAW).unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let board = vault.board(PATH).unwrap();
    let rev = board.file_revision();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#;
    let save = |path: &std::path::Path| vault.export_canvas_image(PATH, rev, path, false, svg);
    let target = out.path().join("Карта.SVG");
    save(&target).unwrap();
    assert_eq!(fs::read(&target).unwrap(), svg);
    fs::write(&target, b"keep").unwrap();
    assert!(save(&target).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"keep");
    let protected = out.path().join(".obsidian");
    fs::create_dir(&protected).unwrap();
    for path in [
        dir.path().join("internal.svg"),
        protected.join("private.svg"),
        out.path().join("wrong.png"),
    ] {
        assert!(save(&path).is_err());
        assert!(!path.exists());
    }
    assert_eq!(fs::read_to_string(&source).unwrap(), RAW);
    fs::write(&source, format!("{RAW}\n")).unwrap();
    let stale = out.path().join("stale.svg");
    assert!(save(&stale).is_err());
    assert!(!stale.exists());
}

#[test]
fn resizing_group_from_top_left_keeps_nested_nodes_stationary() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(PATH);
    let source = r#"{"nodes":[
{"id":"frame","type":"group","x":10,"y":20,"width":200,"height":120,"custom":1.00},
{"id":"inside","type":"text","x":32,"y":50,"width":90,"height":60,"text":"Узел"},
{"id":"nested","type":"group","x":30,"y":40,"width":120,"height":80}],
"edges":[]}"#;
    let original = format!("\u{feff}{}\r\n", source.replace('\n', "\r\n"));
    fs::write(&file, &original).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let board = v.board(PATH).unwrap();
    let draft = board.resize_draft(PATH, "frame").unwrap();
    let next = vault::board::Geometry {
        x: -10,
        y: 5,
        width: 220,
        height: 135,
    };
    let plan = v.plan_card_geometry(&draft, next).unwrap();
    assert!(v.apply_card(&plan, false).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    v.apply_card(&plan, true).unwrap();
    let expected = original.replace(
        r#""x":10,"y":20,"width":200,"height":120"#,
        r#""x":-10,"y":5,"width":220,"height":135"#,
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);
}
