use std::{cell::Cell, fs};
use vault::{Results, SearchIndex, Vault};

fn check(index: &SearchIndex, v: &Vault, term: &str, offset: usize, case: bool) -> Results {
    let expected = v.find(term, offset, case, || false);
    let mut batches = vec![];
    let result = index.find(v, term, offset, case, || false, |r| batches.push(r.clone()));
    assert_eq!(result, expected, "{term} offset {offset} case {case}");
    assert_eq!(batches.is_empty(), result.groups.is_empty());
    for r in batches {
        assert_eq!(r.groups, result.groups[..r.groups.len()]);
        assert_eq!(r.files, offset + r.groups.len());
        assert!(r.total <= result.total);
    }
    result
}
#[test]
fn same_results_ranges_and_unicode_folding() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::create_dir(dir.join("Папка")).unwrap();
    for (name, data) in [
        (
            "Папка/А.md",
            "\u{feff}---\r\nid: 007\r\nempty:\r\n---\r\n# Маяк 🧭\r\n- [ ] позвонить #команда/дело\r\n- [x] позвонить\r\n",
        ),
        (
            "Б.md",
            "мАЯК маяк\nſin Kelvin ΟΣΟΣ ẞab ßcd μµμ É e\u{301}\n- [ ] Проверка",
        ),
        ("Ё.md", "Книга\n[[А|МАЯК]] #команда/срок #важно"),
        ("Пусто.md", ""),
    ] {
        fs::write(dir.join(name), data).unwrap()
    }
    let v = Vault::open(dir).unwrap();
    let idx = SearchIndex::default();
    for q in [
        "нет такого",
        "маяк",
        "МАЯК",
        "ма",
        "Kel",
        "kelvin",
        "Sin",
        "οσος",
        "ßAB",
        "ẞCD",
        "μμμ",
        "e\u{301}",
        "🧭",
        "path:Папка маяк",
        "path:Б",
        "task-todo:позвонить",
        "task-done:",
        "[id: 007]",
        "[empty: null]",
        "tag:#команда",
        "tag:#команда tag:#важно",
        "позвонить #ком",
        "",
    ] {
        for case in [false, true] {
            for offset in [0, 1, 7] {
                check(&idx, &v, q, offset, case);
            }
        }
    }
}
#[test]
fn incremental_changes_rename_delete_and_root() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    for name in ["A.md", "B.md", "C.md"] {
        fs::write(a.path().join(name), "старый").unwrap()
    }
    let v = Vault::open(a.path()).unwrap();
    let idx = SearchIndex::default();
    check(&idx, &v, "парус!", 0, false);
    assert_eq!(idx.stats().indexed, 3);
    check(&idx, &v, "парус!", 0, false);
    assert_eq!(idx.stats().reads, 0);
    assert!(!idx.changed(&v));
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(a.path().join("A.md"), "парусы").unwrap();
    assert!(idx.changed(&v));
    assert_eq!(check(&idx, &v, "парусы", 0, false).files, 1);
    assert_eq!(idx.stats().reads, 1);
    assert!(!idx.changed(&v));
    fs::rename(a.path().join("A.md"), a.path().join("D.md")).unwrap();
    fs::remove_file(a.path().join("B.md")).unwrap();
    fs::write(a.path().join("E.md"), "парусы").unwrap();
    let v = v.rescan(&[]).unwrap().unwrap();
    assert_eq!(check(&idx, &v, "парусы", 0, false).files, 2);
    assert_eq!(idx.stats().indexed, 3);
    fs::write(b.path().join("C.md"), "парусы").unwrap();
    let w = Vault::open(b.path()).unwrap();
    assert_eq!(check(&idx, &w, "парусы", 0, false).files, 1);
    assert_eq!(idx.stats().indexed, 1);
}
#[test]
fn cancel_does_not_publish_or_poison_later_pages() {
    let temp = tempfile::tempdir().unwrap();
    for i in 0..211 {
        fs::write(temp.path().join(format!("{i:03}.md")), "первый второй").unwrap()
    }
    let v = Vault::open(temp.path()).unwrap();
    let idx = SearchIndex::default();
    let stop = Cell::new(false);
    let initial = idx.find(
        &v,
        "первый",
        0,
        false,
        || stop.get(),
        |batch| {
            assert_eq!(batch.files, 1);
            stop.set(true);
        },
    );
    assert_eq!(initial.files, 1);
    assert_eq!(idx.stats().reads, 1);
    assert_eq!(check(&idx, &v, "второй", 200, false).groups.len(), 11);
    assert_eq!(check(&idx, &v, "первый", 0, true).groups.len(), 200);
}
#[test]
fn large_notes_keep_exact_matching() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("Large.md"), "x".repeat(1 << 20) + "\nфиниш").unwrap();
    let v = Vault::open(tmp.path()).unwrap();
    let index = SearchIndex::default();
    check(&index, &v, "нет такого", 0, true);
    assert_eq!(check(&index, &v, "финиш", 0, false).files, 1);
    assert_eq!(index.stats().reads, 1);
}

#[test]
fn panel_watches_survive_other_windows_and_embedded_queries() {
    use std::sync::Arc;
    use vault::{PanelQuery, SearchRequest};

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for path in ["А.md", "Б.md", "Ё.md"] {
        fs::write(dir.join(path), "старый").unwrap();
    }
    let v = Vault::open(dir).unwrap();
    let index = SearchIndex::default();
    let a = Arc::new(PanelQuery::default());
    let b = Arc::new(PanelQuery::default());
    for (owner, excluded) in [(&a, "Б.md;Ё.md"), (&b, "А.md;Ё.md")] {
        let request = SearchRequest {
            excluded,
            ..SearchRequest::new("маяк", 0, false)
        };
        assert_eq!(index.find_panel(&v, request, owner, |_| {}).files, 0);
    }
    fs::write(dir.join("Ё.md"), "маяк в архиве").unwrap();
    assert!(index.changed_panels(&v).is_empty());
    fs::write(dir.join("А.md"), "новый маяк").unwrap();
    // Refresh all masks, including the newly matching file, from a query block.
    let block = SearchRequest::block("маяк", 0);
    assert_eq!(index.find_request(&v, block, || false, |_| {}).files, 2);
    let stale = index.changed_panels(&v);
    assert_eq!(stale.len(), 1);
    assert!(Arc::ptr_eq(&stale[0], &a));
    a.cancel();
    assert!(index.changed_panels(&v).is_empty());
    fs::write(dir.join("Б.md"), "ещё один маяк").unwrap();
    assert!(Arc::ptr_eq(&index.changed_panels(&v)[0], &b));
    drop(b);
    assert!(index.changed_panels(&v).is_empty());
}

#[test]
fn panel_dates_and_excluded_graph_sources() {
    use std::sync::Arc;
    use vault::{Exclusions, PanelQuery, SearchOrder, SearchRequest};

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    fs::write(dir.join("A.md"), "one").unwrap();
    fs::write(dir.join("B.md"), "two").unwrap();
    let v = Vault::open(dir).unwrap();
    let index = SearchIndex::default();
    let owner = Arc::new(PanelQuery::default());
    let request = SearchRequest {
        order: Some(SearchOrder::ModifiedNewest),
        ..SearchRequest::new("path:.md", 0, false)
    };
    assert_eq!(index.find_panel(&v, request, &owner, |_| {}).files, 2);
    let rules = Exclusions::parse("A.md").unwrap();
    let (_, graph) = v.graph_snapshot_excluding(None, &rules, || false).unwrap();
    fs::write(dir.join("A.md"), "new body").unwrap();
    assert!(!graph.changed(&v));
    assert!(Arc::ptr_eq(&index.changed_panels(&v)[0], &owner));
    fs::write(dir.join("B.md"), "new body").unwrap();
    assert!(graph.changed(&v));
}

#[test]
fn shared_graph_snapshot_rereads_only_written_canvas() {
    use std::{collections::BTreeSet, sync::Arc};
    let dir = tempfile::tempdir().unwrap();
    let path = "Links.canvas";
    let card = |target: &str| {
        serde_json::json!({
            "nodes": [{"type":"text","id":"a","text":format!("[[{target}]]"),
                       "x":0,"y":0,"width":200,"height":120}],
            "edges":[]
        })
        .to_string()
    };
    for file in ["Left.md", "East.md"] {
        fs::write(dir.path().join(file), "").unwrap();
    }
    let file = dir.path().join(path);
    fs::write(&file, card("Left")).unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (_, first) = vault.graph_snapshot(None, || false).unwrap();
    let first = Arc::new(first);
    let watch = first.clone();
    let written = BTreeSet::from([path.to_owned()]);
    let rebuild = || {
        vault
            .graph_snapshot_after_writes(Some(&first), &Default::default(), &written, || false)
            .unwrap()
    };
    // Even an identical timestamp and size must bypass the cached facts.
    let (_, same) = rebuild();
    assert_eq!((same.reads, same.reused), (1, 2));
    let time = fs::metadata(&file).unwrap().modified().unwrap();
    fs::write(&file, card("East")).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(time)
        .unwrap();
    let (graph, fresh) = rebuild();
    assert_eq!((fresh.reads, fresh.reused), (1, 2));
    assert!(
        graph
            .links
            .iter()
            .any(|e| graph.nodes[e.from].path == path && graph.nodes[e.to].path == "East.md")
    );
    assert!(
        !graph
            .links
            .iter()
            .any(|e| graph.nodes[e.to].path == "Left.md")
    );
    assert_eq!(watch.reads, 3);
}

#[test]
fn same_stamp_write_during_search_expires_masks_and_tag_rows() {
    use std::collections::BTreeSet;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("A.md");
    fs::write(&file, "#west\r\n").unwrap();
    fs::write(dir.path().join("B.md"), "unrelated").unwrap();
    let stamp = fs::metadata(&file).unwrap().modified().unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let (mut catalog, watch) = vault.watched_tags(|| false).unwrap();
    let index = SearchIndex::default();
    let writer = index.clone();
    let before = index.write_epoch();
    let paths = BTreeSet::from(["A.md".to_owned()]);
    let mut changed = false;
    index.find(
        &vault,
        "west",
        0,
        true,
        || false,
        |_| {
            if changed {
                return;
            }
            changed = true;
            fs::write(&file, "#east\r\n").unwrap();
            fs::OpenOptions::new()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(stamp)
                .unwrap();
            // Called while the search lock is held, just like a concurrent UI save.
            writer.invalidate_paths(&paths);
        },
    );
    assert!(changed);
    assert_ne!(before, index.write_epoch());
    assert_eq!(check(&index, &vault, "east", 0, true).files, 1);
    assert_eq!(index.stats().reads, 1);
    assert_eq!(index.stats().skipped, 1);
    assert_eq!(check(&index, &vault, "west", 0, true).files, 0);
    let delta = watch
        .refresh_after_writes(&vault, &paths, || false)
        .unwrap();
    assert!(delta.apply(&mut catalog).1);
    let rows = catalog.rows(false, false, &BTreeSet::new());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key, "east");
}
