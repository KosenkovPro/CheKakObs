use std::fs;
use vault::{SearchIndex, Vault};
struct Lab {
    _temp: tempfile::TempDir,
    v: Vault,
    idx: SearchIndex,
}
fn lab() -> Lab {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("Daily Notes")).unwrap();
    for (path, body) in [
        (
            "A.md",
            "---\nstatus: Draft\nПроект отчёт: резерв копий\ncount: 30\nowner:\n---\n# Север\nПроект смета\n\nдоговор 2026-09-10\n- [ ] сверить #офис/север\n- [x] ответить",
        ),
        (
            "B.md",
            "# Север\nПроект\nсмета архив\n\n# Юг\nдоговор\n- [x] сверить\n\x60#офис\x60",
        ),
        ("C.md", "договор\nархив\n- [ ] сверить\n- [ ] ответить"),
        (
            "Daily Notes/2026-01.md",
            "---\nstatus: Published\ncount: 4\nowner: \"\"\n---\n# Юг\nпроект новый\nдоговор\n\nцитата \"проверено\" / готово\n#офис",
        ),
        ("Empty.md", ""),
    ] {
        fs::write(
            t.path().join(path),
            format!("\u{feff}{}", body.replace('\n', "\r\n")),
        )
        .unwrap();
    }
    let v = Vault::open(t.path()).unwrap();
    let idx = SearchIndex::default();
    idx.find(&v, "missing", 0, false, || false, |_| {});
    Lab { _temp: t, v, idx }
}
impl Lab {
    fn expect(&self, q: &str, paths: &[&str]) {
        let full = self.v.find(q, 0, false, || false);
        assert!(full.error.is_none(), "{q} {:?}", full.error);
        assert_eq!(
            full.groups
                .iter()
                .map(|g| g.path.as_str())
                .collect::<Vec<_>>(),
            paths,
            "{q}"
        );
        let indexed = self.idx.find(&self.v, q, 0, false, || false, |_| {});
        assert_eq!(full, indexed, "{q}");
    }
}
const D: &str = "Daily Notes/2026-01.md";
#[test]
fn boolean_groups_and_phrases() {
    let lab = lab();
    lab.expect("проект смета", &["A.md", "B.md"]);
    lab.expect("\"проект смета\"", &["A.md"]);
    lab.expect("проект (смета OR договор) -архив", &["A.md", D]);
    lab.expect("смета -архив OR file:C.md", &["A.md", "C.md"]);
    lab.expect("договор -(архив проект)", &["A.md", "C.md", D]);
    lab.expect("-договор", &["Empty.md"]);
    lab.expect("-(-смета)", &["A.md", "B.md"]);
    lab.expect(r#""цитата \"проверено\"""#, &[D]);
    lab.expect("архив OR Проект", &["A.md", "B.md", "C.md", D]);
    lab.expect("договор OR отсутствует", &["A.md", "B.md", "C.md", D]);
    lab.expect("проект (архив OR новый)", &["B.md", D]);
    assert!(lab.idx.stats().skipped > 0);
}
#[test]
fn scopes_and_positions() {
    let lab = lab();
    lab.expect("line:(проект смета)", &["A.md"]);
    lab.expect("block:(проект смета)", &["A.md", "B.md"]);
    lab.expect("section:(смета договор)", &["A.md"]);
    lab.expect("проект -line:(проект смета)", &["B.md", D]);
    lab.expect("task:сверить", &["A.md", "B.md", "C.md"]);
    lab.expect("task-done:(ответить OR сверить)", &["A.md", "B.md"]);
    lab.expect("task-todo:(сверить ответить)", &[]);
    lab.expect("tag:#офис -task-done:ответить", &[D]);
    lab.expect("match-case:проект ignore-case:ДОГОВОР", &[D]);
    lab.expect("content:смета path:(A.md OR B.md)", &["A.md", "B.md"]);
    lab.expect("file:/^2026/ path:\"Daily Notes/\"", &[D]);
    lab.expect(r"/\d{4}-\d{2}-\d{2}/", &["A.md"]);
    lab.expect(r"/проверено. \//", &[D]);
    let hits = lab.v.find("договор смета", 0, false, || false);
    let lines = &hits.groups[0].lines;
    assert_eq!(lines[0].row, 7);
    assert_eq!(lines[0].matched, "смета");
    assert_eq!(lines[1].row, 9);
    assert_eq!(lines[1].matched, "договор");
}
#[test]
fn property_expressions() {
    let lab = lab();
    lab.expect("[status:Draft OR Published]", &["A.md", D]);
    lab.expect("[/sta.*/:/^pub/] договор", &[D]);
    lab.expect("[Проект отчёт: резерв копий]", &["A.md"]);
    lab.expect("[count:>5]", &["A.md"]);
    lab.expect("[count:<=4]", &[D]);
    lab.expect("[owner:null]", &["A.md"]);
    lab.expect("[owner:\"\"]", &[D]);
    lab.expect("[status:(Draft OR Published)] -[owner:null]", &[D]);
}
#[test]
fn syntax_errors_are_not_empty_matches() {
    let lab = lab();
    for query in [
        "(",
        "слово)",
        "()",
        "слово OR",
        "OR слово",
        "-",
        "[id:",
        "[id:>]",
        "/[/",
        "/abc",
        "\"слово",
        "task:(a OR )",
        "content:",
        "file:",
        "tag:",
        "line:()",
        &"-".repeat(80),
        &"a ".repeat(120),
    ] {
        let r = lab.idx.find(
            &lab.v,
            query,
            0,
            false,
            || false,
            |_| panic!("invalid partial result"),
        );
        assert!(r.error.is_some(), "{query}");
        assert_eq!(lab.idx.stats().reads, 0);
    }
    lab.expect("смета", &["A.md", "B.md"]);
}
#[test]
fn task_continuation_and_nested_checkbox() {
    let lab = lab();
    let dir = lab._temp.path();
    fs::write(
        dir.join("B.md"),
        "- [ ] Письмо\r\n  согласовать завтра\r\n  - [x] позвонить\r\n- [ ] встреча",
    )
    .unwrap();
    lab.expect("task-todo:(Письмо завтра)", &["B.md"]);
    lab.expect("task-todo:позвонить", &[]);
    lab.expect("task-done:позвонить", &["B.md"]);
    lab.expect("task-todo:(завтра встреча)", &[]);
    lab.expect("\"Письмо\n  согласовать\"", &["B.md"]);
}

#[test]
fn hit_selection_uses_full_range_and_rejects_stale_buffers() {
    let dir = tempfile::tempdir().unwrap();
    let token = "Фонарь".repeat(18);
    let text = format!("🧭\n{}{token} {token}", "🌱".repeat(140));
    fs::write(
        dir.path().join("A.md"),
        format!("\u{feff}{}", text.replace('\n', "\r\n")),
    )
    .unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let results = v.find(&token, 0, false, || false);
    let hits = &results.groups[0].lines;
    assert_eq!(hits.len(), 2);
    for (hit, (start, _)) in hits.iter().zip(text.match_indices(&token)) {
        assert!(hit.matched.len() < token.len());
        assert_eq!(hit.selection_in(&text), Some(start..start + token.len()));
        assert_eq!(hit.selection_in(&text.replace('🧭', "🌙")), None);
        assert_eq!(hit.selection_in(""), None);
    }
}
