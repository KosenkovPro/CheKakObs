use std::{
    fs,
    time::{Duration, SystemTime},
};
use vault::{Results, SearchIndex, SearchOrder, SearchPreferences, SearchRequest, Vault};

fn panel(v: &Vault, p: &SearchPreferences, q: &str, offset: usize) -> Results {
    SearchIndex::default().find_request(
        v,
        SearchRequest::panel(q, offset, true, p),
        || false,
        |r| assert!(r.copy_text(false).is_none()),
    )
}

#[test]
fn global_order_and_copy_across_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for folder in ["А", "Б"] {
        fs::create_dir(dir.join(folder)).unwrap()
    }
    for n in 0..211 {
        let file = dir.join(format!(
            "{}/Маяк{n:03}.md",
            if n % 2 == 0 { "Б" } else { "А" }
        ));
        fs::write(&file, "test").unwrap();
        fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1700000000 - n * 10))
            .unwrap()
    }
    let v = Vault::open(dir).unwrap();
    for order in SearchOrder::SEARCH {
        let p = SearchPreferences {
            order,
            ..Default::default()
        };
        let first = panel(&v, &p, "test", 0);
        let last = panel(&v, &p, "test", 200);
        assert_eq!(first.paths, last.paths);
        assert_eq!(first.groups.len(), 200);
        assert_eq!(last.groups.len(), 11);
        assert_eq!(
            first
                .groups
                .iter()
                .chain(&last.groups)
                .map(|g| &g.path)
                .collect::<Vec<_>>(),
            first.paths.iter().collect::<Vec<_>>()
        );
        assert_eq!(last.copy_text(false).unwrap(), first.paths.join("\n"));
        let wiki = last.copy_text(true).unwrap();
        assert_eq!(wiki.lines().count(), 211);
        assert!(wiki.contains("- [[Б/Маяк210]]"));
        match order {
            SearchOrder::Relevance | SearchOrder::Name | SearchOrder::ModifiedNewest => {
                assert_eq!(first.paths[0], "Б/Маяк000.md")
            }
            SearchOrder::NameDescending | SearchOrder::ModifiedOldest => {
                assert_eq!(first.paths[0], "Б/Маяк210.md")
            }
            _ => {
                let mut times = first
                    .paths
                    .iter()
                    .filter_map(|path| fs::metadata(dir.join(path)).unwrap().created().ok())
                    .collect::<Vec<_>>();
                if order == SearchOrder::CreatedNewest {
                    times.reverse()
                }
                assert!(times.is_sorted())
            }
        }
    }
}

#[test]
fn explain_and_context_preserve_offsets() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("А.md"), "до 🦀\r\nТест\r\nпосле").unwrap();
    let v = Vault::open(tmp.path()).unwrap();
    let q = "file:А (Тест OR test) -архив";
    let mut p = SearchPreferences::default();
    let plain = panel(&v, &p, q, 0);
    p.extended = true;
    let more = panel(&v, &p, q, 0);
    let a = &plain.groups[0].lines[0];
    let b = &more.groups[0].lines[0];
    assert_eq!(a.row, b.row);
    assert_eq!(a.matched, b.matched);
    assert_eq!(a.before, "");
    assert_eq!(b.before, "до 🦀\n");
    assert_eq!(b.after, "\nпосле");
    for term in ["в имени файла", " или ", "исключить", "с учётом регистра"]
    {
        assert!(more.explanation.contains(term))
    }
    assert!(panel(&v, &p, "(", 0).copy_text(true).is_none())
}

#[test]
fn private_history_and_workspace_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let v = Vault::open(tmp.path()).unwrap();
    let old = v.workspace().unwrap();
    let mut next = old.clone();
    let p = &mut next.search;
    for n in 0..25 {
        p.remember(&format!("маяк {n}"))
    }
    p.remember(" маяк 8 ");
    assert_eq!(p.recent[0], "маяк 8");
    assert_eq!(p.recent[1], "маяк 24");
    assert_eq!(p.recent.len(), 20);
    assert!(!p.recent.contains(&"маяк 4".to_owned()));
    p.history_off = true;
    p.remember("secret");
    assert_eq!(p.recent[0], "маяк 8");
    p.order = SearchOrder::ModifiedNewest;
    v.save_workspace(&old, &next).unwrap();
    assert_eq!(Vault::open(tmp.path()).unwrap().workspace().unwrap(), next);
    assert!(v.save_workspace(&old, &old).is_err());
    assert_eq!(tmp.path().read_dir().unwrap().count(), 0)
}

#[test]
fn relevance_ranks_before_paging_and_preserves_explicit_name_order() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = [
        "Река.md",
        "Река рядом.md",
        "Где Река.md",
        "Я.md",
        "Б.md",
        "А.md",
    ];
    for (path, body) in paths.iter().zip([
        "Река",
        "Река",
        "Река",
        "Река Река Река",
        "Река",
        "поздно Река",
    ]) {
        fs::write(tmp.path().join(path), body).unwrap();
    }
    let v = Vault::open(tmp.path()).unwrap();
    let mut prefs = SearchPreferences::default();
    let first = panel(&v, &prefs, "Река", 0);
    assert_eq!(first.paths, paths);
    let tail = panel(&v, &prefs, "Река", 3);
    assert_eq!(tail.path_digest, first.path_digest);
    assert_eq!(tail.groups, first.groups[3..]);
    prefs.order = SearchOrder::Name;
    assert_eq!(panel(&v, &prefs, "Река", 0).paths[0], "А.md");
}
