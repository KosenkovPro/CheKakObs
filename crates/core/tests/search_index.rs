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
