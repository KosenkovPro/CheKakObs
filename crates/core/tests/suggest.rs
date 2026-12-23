use std::fs;
use vault::{
    Exclusions, Vault,
    suggest::{Cache, Choice, Query},
};

fn lab() -> (tempfile::TempDir, Vault) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for folder in ["Архив", "Идеи"] {
        fs::create_dir(dir.join(folder)).unwrap()
    }
    for (name, text) in [
        ("Здесь.md", "# Локально\nПервая строка ^abc-123\n"),
        ("Архив/Маяк.md", "---\naliases: [Свет]\n---\n# Заголовок"),
        (
            "Идеи/Маяк.md",
            "\u{feff}---\r\naliases: [Свет, Лампа]\r\n---\r\n# Восток\r\n## Место\r\nОстров ^island\r\n# Запад\r\n## Место\r\n```\r\n# Запрет\r\nЛожный ^hidden\r\n```",
        ),
        ("Маяк.md", "Обычный"),
        (
            "Идеи/Море.md",
            "---\naliases: [Волна]\n---\nНазвание\n===\n",
        ),
        ("Карта.canvas", "{}"),
        ("Реестр.base", ""),
        ("Вид.png", "synthetic"),
    ] {
        fs::write(dir.join(name), text).unwrap()
    }
    let v = Vault::open(dir).unwrap();
    (temp, v)
}
fn matches(v: &Vault, c: &Cache, draft: &str) -> Vec<Choice> {
    let query = Query::parse(draft, draft.len()).unwrap();
    let result = c.complete(
        v,
        "Здесь.md",
        draft,
        &query,
        &Exclusions::parse("Архив").unwrap(),
        || false,
    );
    for row in &result.choices {
        assert!(row.valid(v, "Здесь.md", draft), "{row:?}")
    }
    result.choices
}

#[test]
fn candidates_aliases_exclusions_and_revision() {
    let (d, v) = lab();
    let c = Cache::default();
    let hits = matches(&v, &c, "🦀 ![[свет");
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].replacement(), "[[Идеи/Маяк|Свет]]");
    assert!(!hits[0].excluded && hits[1].excluded);
    let links = matches(&v, &c, "[[Маяк");
    assert_eq!(links.len(), 3);
    for row in links {
        assert_eq!(v.link_targets("Здесь.md", &row.link), [row.path])
    }
    assert_eq!(matches(&v, &c, "[[Волн")[0].link, "Море|Волна");
    for path in ["Карта.canvas", "Реестр.base", "Вид.png"] {
        assert_eq!(matches(&v, &c, &format!("[[{path}"))[0].link, path)
    }
    fs::write(
        d.path().join("Идеи/Маяк.md"),
        "---\naliases: [Новый]\n---\n",
    )
    .unwrap();
    assert!(!hits[0].valid(&v, "Здесь.md", ""));
    assert_eq!(matches(&v, &c, "[[Свет").len(), 1);
    assert_eq!(matches(&v, &c, "[[новый").len(), 1)
}
#[test]
fn fragments_are_addressable_in_drafts_and_across_files() {
    let (_d, v) = lab();
    let c = Cache::default();
    assert_eq!(matches(&v, &c, "# Черновик\n[[#чер")[0].link, "#Черновик");
    assert_eq!(
        matches(&v, &c, "Текст ^new-id\n[[#^тек")[0].link,
        "#^new-id"
    );
    let headings = matches(&v, &c, "[[Идеи/Маяк#место");
    assert_eq!(headings.len(), 2);
    assert_eq!(headings[0].link, "Идеи/Маяк#Восток#Место");
    assert_eq!(headings[1].link, "Идеи/Маяк#Запад#Место");
    assert_eq!(matches(&v, &c, "[[## назва")[0].link, "Море#Название");
    assert_eq!(matches(&v, &c, "[[^^остр")[0].link, "Идеи/Маяк#^island");
    assert!(matches(&v, &c, "[[## запрет").is_empty());
    assert!(matches(&v, &c, "[[^^hidden").is_empty());
}
#[test]
fn context_and_atomic_range() {
    for raw in [
        "\\[[не",
        "---\nkey: [[a\n---\n",
        "~~~\n[[a\n~~~",
        "    [[a",
        " `[[a`",
        "[[a|п",
        "[[текст|подпись",
        "[[старый]]",
        "[[x\nпродолжение",
    ] {
        let at = raw.find("[[a").map_or(raw.len(), |i| i + 3);
        assert!(Query::parse(raw, at).is_none(), "{raw}")
    }
    let (_d, v) = lab();
    let text = "🦀 ![[Вол|Своя подпись]] дальше";
    let at = text.find('|').unwrap();
    let q = Query::parse(text, at).unwrap();
    let cache = Cache::default();
    let results = cache.complete(&v, "Здесь.md", text, &q, &Default::default(), || false);
    let mut next = text.to_string();
    next.replace_range(q.range.clone(), &results.choices[0].replacement());
    assert_eq!(next, "🦀 ![[Море|Своя подпись]] дальше");
    assert!(
        cache
            .complete(&v, "Здесь.md", text, &q, &Default::default(), || true)
            .choices
            .is_empty()
    )
}
