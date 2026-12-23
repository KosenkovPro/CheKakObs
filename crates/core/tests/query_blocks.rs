use std::fs;
use vault::{QueryWatch, SearchIndex, SearchRequest, Vault};

#[test]
fn fenced_queries_use_markdown_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Табло.md");
    let body = format!(
        "\u{feff}---\r\nname: query\r\n---\r\n````md\r\n```query\r\nложь\r\n```\r\n````\r\n\r\n~~~query\r\n file:Маяк\r\n (волна OR море)\r\n~~~\r\n```query\r\n```\r\n```query\r\n{}\r\n```",
        "ю".repeat(2050)
    );
    fs::write(&file, &body).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let rows = v.reading("Табло.md").unwrap();
    let terms = rows
        .iter()
        .filter_map(|line| line.code.as_ref()?.header.as_ref()?.query())
        .collect::<Vec<_>>();
    assert_eq!(terms.len(), 3);
    assert_eq!(terms[0].as_deref(), Ok("file:Маяк\n (волна OR море)"));
    assert!(terms[1].is_err() && terms[2].is_err());
    assert_eq!(fs::read(file).unwrap(), body.as_bytes())
}
#[test]
fn watch_is_independent_of_the_last_query() {
    let tmp = tempfile::tempdir().unwrap();
    for i in 0..21 {
        fs::write(tmp.path().join(format!("Маяк{i:02}.md")), "Море\nволна").unwrap()
    }
    let v = Vault::open(tmp.path()).unwrap();
    let index = SearchIndex::default();
    let watch = QueryWatch::capture(&v, || false).unwrap();
    for (offset, n) in [(0, 10), (10, 10), (20, 1)] {
        let r = index.find_request(
            &v,
            SearchRequest::block("file:Маяк\n(волна OR море)", offset),
            || false,
            |_| {},
        );
        assert_eq!(r.groups.len(), n);
        assert_eq!(r.files, 21);
        assert!(r.paths.is_empty() && r.explanation.is_empty());
        assert_eq!(r.groups[0].path, format!("Маяк{offset:02}.md"));
    }
    index.find(&v, "file:Маяк20 море", 0, false, || false, |_| {});
    assert!(!watch.changed(&v, || false));
    fs::write(tmp.path().join("Маяк01.md"), "нет").unwrap();
    assert!(watch.changed(&v, || false));
    assert!(QueryWatch::capture(&v, || true).is_none());
    let r = index.find_request(&v, SearchRequest::block("волна", 0), || true, |_| panic!());
    assert_eq!(r.files, 0)
}
