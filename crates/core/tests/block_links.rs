use std::fs;
use vault::{
    Vault, fragment_row,
    suggest::{Cache, Choice, Query},
};
fn lab(from: &str, to: &str) -> (tempfile::TempDir, Vault) {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("A.md"), from).unwrap();
    fs::write(d.path().join("B.md"), to).unwrap();
    let v = Vault::open(d.path()).unwrap();
    (d, v)
}
fn options(v: &Vault, draft: &str) -> (Query, Vec<Choice>) {
    let at = draft.find("find").unwrap() + 4;
    let q = Query::parse(draft, at).unwrap();
    let list = Cache::default().complete(v, "A.md", draft, &q, &Default::default(), || false);
    (
        q,
        list.choices.into_iter().filter(Choice::needs_id).collect(),
    )
}
#[test]
fn pair_roundtrip() {
    let from = "🙂 [[B#^find";
    for block in [
        "find\nстрока",
        "> find\n> many",
        "- find\n- two",
        "|find|b|\n|---|---|\n|c|d|",
    ] {
        let to = format!(
            "\u{feff}---\r\nid: 007\r\n---\r\n# Title\r\n{}\r\n\r\nnext",
            block.replace('\n', "\r\n")
        );
        let (d, v) = lab(from, &to);
        let (q, list) = options(&v, from);
        assert_eq!(list.len(), 1, "{block}");
        let c = &list[0];
        let mut p = c
            .edit(&v, &v.read("A.md").unwrap(), from, &q, Default::default())
            .unwrap()
            .pair
            .unwrap();
        let read = || fs::read_to_string(d.path().join("B.md")).unwrap();
        assert_eq!(read(), to);
        let (a, b) = p.toggle(&v).unwrap();
        assert_eq!(fragment_row(&b.text, &c.link), Some(4));
        assert!(b.text.contains(if block.starts_with("find") {
            "строка ^"
        } else {
            "\n\n^"
        }));
        assert!(read().starts_with("\u{feff}---\r\nid: 007\r\n---\r\n"));
        assert!(a.text.contains("[[B#^"));
        assert!(options(&v, from).1.is_empty());
        p.toggle(&v).unwrap();
        assert_eq!(read(), to);
        assert_eq!(v.read("A.md").unwrap().text, from);
        assert_eq!(p.toggle(&v).unwrap().1.rev, b.rev);
    }
}
#[test]
fn stale_pair_never_overwrites() {
    let from = "[[B#^find";
    for path in ["A.md", "B.md"] {
        let (d, v) = lab(from, "find");
        let (q, list) = options(&v, from);
        let mut p = list[0]
            .edit(&v, &v.read("A.md").unwrap(), from, &q, Default::default())
            .unwrap()
            .pair
            .unwrap();
        fs::write(d.path().join(path), "outside").unwrap();
        assert!(p.toggle(&v).is_err());
        for (name, old) in [("A.md", from), ("B.md", "find")] {
            assert_eq!(
                v.read(name).unwrap().text,
                if name == path { "outside" } else { old }
            )
        }
    }
}
#[test]
fn local_replacement_in_both_directions() {
    for draft in ["🙂 FIND\n\n[[#^find", "[[#^find\n\n🙂 FIND"] {
        let (_d, v) = lab(draft, "");
        let (q, list) = options(&v, draft);
        assert_eq!(list.len(), 1);
        let edit = list[0]
            .edit(&v, &v.read("A.md").unwrap(), draft, &q, Default::default())
            .unwrap();
        assert!(edit.pair.is_none());
        let mut text = draft.to_owned();
        text.replace_range(edit.range, &edit.text);
        assert!(text[..edit.cursor].ends_with("]]"));
        assert!(text.contains("FIND ^"));
        assert_eq!(v.read("A.md").unwrap().text, draft);
    }
}
#[test]
fn ignore_metadata_code_comments_and_existing_ids() {
    let from = "[[B#^find";
    let (_d, v) = lab(
        from,
        "---\nk: find\n---\n# find\n\n~~~\nfind\n~~~\n\n%% find %%\n\nfind ^id\n\n> find\n\n^abc\n\n![[find]]",
    );
    assert!(options(&v, from).1.is_empty());
}
