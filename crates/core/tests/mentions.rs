use std::fs;
use vault::{SearchOrder, Vault, mentions::Options};

fn fixture() -> (tempfile::TempDir, Vault) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for folder in ["А", "Б", "Архив"] {
        fs::create_dir(dir.join(folder)).unwrap()
    }
    for (name, body) in [
        (
            "А/Маяк.md",
            "---\naliases: [Свет, Берег моря]\n---\nМаяк [[Маяк]]",
        ),
        ("Б/Маяк.md", "Другой"),
        (
            "А/Здесь.md",
            "[[Маяк#Раздел|Свет]] и [Маяк](Маяк.md)\n\nСветлый маяк! Берег моря. Свет.",
        ),
        ("Б/Рядом.md", "[[Маяк]] [Свет](../А/Маяк.md)"),
        ("Архив/Старый.md", "Свет [[А/Маяк]]"),
        (
            "Полотно.canvas",
            r#"{"nodes":[{"type":"file","file":"А/Маяк.md"}],"edges":[]}"#,
        ),
        (
            "Защита.md",
            "---\naliases: [Маяк]\n---\n`Маяк` #Маяк <!-- Свет --> %% Маяк %% https://example.test/Свет [Маяк](https://a)\n~~~rust\nСвет [[А/Маяк]]\n~~~\n\n    Маяк\n",
        ),
    ] {
        fs::write(dir.join(name), body).unwrap()
    }
    let v = Vault::open(dir).unwrap();
    (tmp, v)
}
#[test]
fn separated_and_filtered_contexts() {
    let (_tmp, v) = fixture();
    let mut options = Options {
        excluded: "Архив".into(),
        ..Default::default()
    };
    let r = v.mentions("А/Маяк.md", &options, || false).unwrap();
    assert_eq!(r.linked.len(), 4, "{r:?}");
    assert_eq!(r.linked.iter().map(|g| g.count).sum::<usize>(), 5);
    assert_eq!(r.plain.len(), 1, "{r:?}");
    let hits = &r.plain[0].hits;
    assert_eq!(
        hits.iter().map(|h| h.text.as_str()).collect::<Vec<_>>(),
        ["маяк", "Берег моря", "Свет"]
    );
    assert_eq!(hits[0].row, 2);
    assert_eq!(hits[0].before, "Светлый ");
    assert_eq!(r.linked[0].hits[0].text, "[[Маяк#Раздел|Свет]]");
    assert!(!r.linked[0].hits[0].can_link());
    options.filter = "path:Б/".into();
    let r = v.mentions("А/Маяк.md", &options, || false).unwrap();
    assert_eq!(r.linked.len(), 1);
    assert_eq!(r.linked[0].count, 1);
    assert_eq!(r.linked[0].hits[0].text, "[Свет](../А/Маяк.md)");
    options.filter = "(".into();
    assert!(v.mentions("А/Маяк.md", &options, || false).is_err());
    options.filter.clear();
    assert!(v.mentions("А/Маяк.md", &options, || true).is_err())
}

#[test]
fn only_one_occurrence_preserving_bytes_and_revisions() {
    let (tmp, v) = fixture();
    let path = tmp.path().join("А/Здесь.md");
    let body = "\u{feff}---\r\nnumber: 007\r\n---\r\nДо\r\nСвет и Свет\r\nпосле\r\n";
    fs::write(&path, body).unwrap();
    let options = Options {
        filter: "file:Здесь".into(),
        expanded: true,
        ..Default::default()
    };
    let r = v.mentions("А/Маяк.md", &options, || false).unwrap();
    let h = &r.plain[0].hits[1];
    assert!(h.before.ends_with("До\nСвет и "));
    assert_eq!(h.after, "\nпосле\n");
    let n = v.link_mention(h).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        body.replace("и Свет", "и [[А/Маяк|Свет]]")
    );
    assert_eq!(
        v.resolve(&n.path, &n.links[0]).as_deref(),
        Some("А/Маяк.md")
    );
    assert!(v.link_mention(&r.plain[0].hits[0]).is_err());
    let r = v.mentions("А/Маяк.md", &options, || false).unwrap();
    assert_eq!((r.linked[0].count, r.plain[0].count), (1, 1));
    assert!(r.plain[0].hits[0].can_link());
    fs::write(tmp.path().join("А/Маяк.md"), "Другая цель").unwrap();
    assert!(v.link_mention(&r.plain[0].hits[0]).is_err());
    assert_eq!(v.read("А/Здесь.md").unwrap().rev, n.rev)
}

#[test]
fn alias_separator_is_not_a_table() {
    let (tmp, v) = fixture();
    let path = tmp.path().join("А/Здесь.md");
    let body = "Свет и [[А/Маяк|Свет]]\n\n| Имя | Год |\n| --- | --- |\n| Свет | 2025 |\n";
    fs::write(&path, body).unwrap();
    let options = Options {
        filter: "file:Здесь".into(),
        ..Default::default()
    };
    let r = v.mentions("А/Маяк.md", &options, || false).unwrap();
    let hits = &r.plain[0].hits;
    assert_eq!(hits.len(), 2);
    assert!(hits[0].can_link());
    assert!(!hits[1].can_link());
    assert!(v.link_mention(&hits[1]).is_err());
    let out = v.link_mention(&hits[0]).unwrap();
    assert_eq!(out.text, body.replacen("Свет", "[[А/Маяк|Свет]]", 1));
}
#[test]
fn order_and_shadowed_target() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("А")).unwrap();
    for name in ["Маяк.md", "А/Маяк.md", "А/Я.md", "А/Б.md"] {
        fs::write(root.join(name), "Маяк").unwrap()
    }
    let v = Vault::open(root).unwrap();
    let options = Options {
        order: SearchOrder::NameDescending,
        ..Default::default()
    };
    let r = v.mentions("Маяк.md", &options, || false).unwrap();
    assert_eq!(r.plain[0].path, "А/Я.md");
    let n = v.link_mention(&r.plain[0].hits[0]).unwrap();
    assert_eq!(n.text, "[[../Маяк|Маяк]]");
    assert_eq!(v.resolve(&n.path, &n.links[0]).as_deref(), Some("Маяк.md"))
}

#[test]
fn mention_navigation_checks_the_whole_revision_and_preserves_exact_utf8_spans() {
    let (_tmp, v) = fixture();
    let r = v
        .mentions("А/Маяк.md", &Options::default(), || false)
        .unwrap();
    for groups in [&r.linked, &r.plain] {
        let group = groups.iter().find(|g| g.path == "А/Здесь.md").unwrap();
        let body = v.read(&group.path).unwrap().text;
        assert!(group.hits.len() >= 2);
        for mention in &group.hits {
            let hit = mention.navigation();
            let span = hit.selection_in(&body).unwrap();
            assert_eq!(body[span.clone()], mention.text);
            assert_eq!(body[..span.start].matches('\n').count(), hit.row as usize);
            assert!(hit.selection_in(&format!("{body} ")).is_none());
        }
    }
}
