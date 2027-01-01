use std::fs;
use vault::{
    ComposeRequest, LinkFormat, LinkPath, LinkPolicy, PlacementMode, Replacement, Vault,
    fragment_row, links,
};

const SOURCE: &str = "Журнал/Сегодня.md";
const DEST: &str = "Темы/Дорога (1).md";
fn fixture() -> (tempfile::TempDir, Vault) {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    for p in ["Журнал", "Темы", "Архив", "Журнал/Темы"] {
        fs::create_dir(dir.join(p)).unwrap()
    }
    for (p, s) in [
        (SOURCE, "\u{feff}---\r\nid: 007\r\n---\r\nМаршрут\r\n"),
        (
            DEST,
            "---\naliases: [Маршрут]\n---\n# Первая часть\nПуть ^route\n# Конец\nСтоп",
        ),
        ("Темы/Фото 1.png", "asset"),
        ("Темы/Звук 1.wav", "asset"),
        ("Темы/Доска 2.canvas", r#"{"nodes":[],"edges":[]}"#),
    ] {
        fs::write(dir.join(p), s).unwrap()
    }
    let v = Vault::open(dir).unwrap();
    (d, v)
}
fn styles() -> impl Iterator<Item = LinkFormat> {
    [LinkPath::Shortest, LinkPath::Relative, LinkPath::Vault]
        .into_iter()
        .flat_map(|path| [false, true].map(move |markdown| LinkFormat { path, markdown }))
}
#[test]
fn six_addresses_and_embeds() {
    let (_d, v) = fixture();
    for (format, expected) in styles().zip([
        "[[Дорога (1)#Первая часть|План]]",
        "[План](Дорога%20%281%29.md#Первая%20часть)",
        "[[../Темы/Дорога (1)#Первая часть|План]]",
        "[План](../Темы/Дорога%20%281%29.md#Первая%20часть)",
        "[[Темы/Дорога (1)#Первая часть|План]]",
        "[План](Темы/Дорога%20%281%29.md#Первая%20часть)",
    ]) {
        let s = v
            .new_link(SOURCE, DEST, "#Первая часть", Some("План"), format)
            .unwrap();
        assert_eq!(s, expected);
        let raw = &links(&s)[0];
        assert_eq!(v.resolve(SOURCE, raw).as_deref(), Some(DEST));
        assert_eq!(fragment_row(&v.read(DEST).unwrap().text, raw), Some(3));
        let n = v.read(SOURCE).unwrap();
        let body = format!("!{s}");
        let page = v.reading_buffer(n, body).unwrap();
        assert_eq!(page.lines[0].text, "План");
        assert!(
            page.lines
                .iter()
                .any(|r| r.depth == 1 && r.text.contains("Путь"))
        );
        assert!(!page.lines.iter().any(|r| r.text.contains("Стоп")));
        let block = v.new_link(DEST, DEST, "#^route", None, format).unwrap();
        assert_eq!(links(&block)[0], "#^route");
        for asset in ["Темы/Фото 1.png", "Темы/Звук 1.wav", "Темы/Доска 2.canvas"]
        {
            let link = v.new_link(SOURCE, asset, "", None, format).unwrap();
            let raw = &links(&link)[0];
            let resolved = v
                .picture_target(SOURCE, raw)
                .or_else(|| v.audio_target(SOURCE, raw))
                .or_else(|| v.board_target(SOURCE, raw));
            assert_eq!(resolved.unwrap().unwrap(), asset);
        }
    }
}
#[test]
fn move_and_undo_preserve_labels_fragments_and_bytes() {
    let (d, mut v) = fixture();
    let mut body = v.read(SOURCE).unwrap().text;
    for format in styles() {
        let text = v
            .new_link(SOURCE, DEST, "#Первая часть", Some("Маршрут"), format)
            .unwrap();
        body.push_str(&format!("!{text}\n"))
    }
    v.save(SOURCE, &v.read(SOURCE).unwrap().rev, &body).unwrap();
    let before = fs::read(d.path().join(SOURCE)).unwrap();
    for (from, to) in [(DEST, "Архив/Новый путь.md"), (SOURCE, "Архив/День.md")]
    {
        let plan = v.plan_rename(from, to).unwrap();
        v.apply_rename(plan, LinkPolicy::Once).unwrap();
        let (source, target) = if from == DEST {
            (SOURCE, to)
        } else {
            (to, DEST)
        };
        let n = v.read(source).unwrap();
        assert_eq!(n.links.len(), 6);
        for raw in n.links {
            assert_eq!(v.resolve(source, &raw).as_deref(), Some(target), "{raw}");
            assert_eq!(fragment_row(&v.read(target).unwrap().text, &raw), Some(3))
        }
        assert_eq!(
            v.reading(source)
                .unwrap()
                .iter()
                .filter(|r| r.depth == 0 && r.text == "Маршрут" && !r.spans.is_empty())
                .count(),
            6
        );
        v.undo_rename().unwrap();
        assert_eq!(fs::read(d.path().join(SOURCE)).unwrap(), before)
    }
}
#[test]
fn literal_percent_in_headings_and_wav_embed() {
    let (_d, v) = fixture();
    for format in styles() {
        let rendered = v
            .new_link(SOURCE, DEST, "#Цена 100%20 и рост", None, format)
            .unwrap();
        let raw = &links(&rendered)[0];
        assert_eq!(fragment_row("# Цена 100%20 и рост\n", raw), Some(0));
        let wav = v
            .new_link(SOURCE, "Темы/Звук 1.wav", "", None, format)
            .unwrap();
        let embed = vault::recording_embed("До", &wav);
        assert!(embed.starts_with("\n\n!"));
        let page = v.reading_buffer(v.read(SOURCE).unwrap(), embed).unwrap();
        assert!(
            page.lines
                .iter()
                .any(|r| r.text.contains("▶  Темы/Звук 1.wav"))
        );
    }
}

#[test]
fn shadowed_root_and_percent_collision() {
    let (d, _) = fixture();
    for p in [
        "Журнал/Темы/Дорога (1).md",
        "Темы/Тест 1.md",
        "Темы/Тест%201.md",
    ] {
        fs::write(d.path().join(p), "").unwrap()
    }
    let v = Vault::open(d.path()).unwrap();
    let style = LinkFormat {
        path: LinkPath::Vault,
        markdown: true,
    };
    let rendered = v.new_link(SOURCE, DEST, "", None, style).unwrap();
    assert!(rendered.contains("../Темы/"));
    assert_eq!(
        v.resolve(SOURCE, &links(&rendered)[0]).as_deref(),
        Some(DEST)
    );
    assert!(
        v.new_link(SOURCE, "Темы/Тест 1.md", "", None, style)
            .is_err()
    );
    assert!(
        v.new_link(SOURCE, DEST, "", Some("bad](x)"), style)
            .is_err()
    );
}

#[test]
fn persistence_mention_and_extract() {
    let (d, mut v) = fixture();
    let old = v.workspace().unwrap();
    let mut next = old.clone();
    next.links = LinkFormat {
        path: LinkPath::Relative,
        markdown: true,
    };
    let raw = fs::read(d.path().join(SOURCE)).unwrap();
    v.save_workspace(&old, &next).unwrap();
    let format = Vault::open(d.path()).unwrap().workspace().unwrap().links;
    assert_eq!(format, next.links);
    assert_eq!(raw, fs::read(d.path().join(SOURCE)).unwrap());
    let report = v.mentions(DEST, &Default::default(), || false).unwrap();
    let n = v
        .link_mention_with(&report.plain[0].hits[0], format)
        .unwrap();
    assert!(n.text.ends_with("[Маршрут](../Темы/Дорога%20%281%29.md)\n"));
    let req = ComposeRequest {
        heading: None,
        from: SOURCE.into(),
        rev: n.rev,
        to: "Архив/Новая тема.md".into(),
        selection: Some(n.text.find('[').unwrap()..n.text.len()),
        mode: PlacementMode::New,
        replacement: Replacement::Embed,
        template: String::new(),
    };
    let plan = v.plan_composition_with(req, format).unwrap();
    v.apply_composition(plan).unwrap();
    assert!(
        v.read(SOURCE)
            .unwrap()
            .text
            .ends_with("![Новая тема](../Архив/Новая%20тема.md)\n")
    );
    v.undo_composition().unwrap();
    assert_eq!(v.read(SOURCE).unwrap().text, n.text)
}

#[test]
fn tree_drop_keeps_order_and_resolves_duplicate_names_without_copying() {
    let (dir, _) = fixture();
    let other = "Архив/Дорога (1).md";
    fs::write(dir.path().join(other), "другая").unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let before = fs::read(dir.path().join(SOURCE)).unwrap();
    let src = v.read(SOURCE).unwrap().text;
    let paths = [other, DEST, "Темы/Фото 1.png", "Темы/Доска 2.canvas"];
    for style in styles() {
        for embed in [false, true] {
            let at = src.len();
            let edit = v
                .drop_document_links(SOURCE, &src, at, &paths, style, embed)
                .unwrap();
            assert_eq!(edit.range, at..at);
            let expected = paths
                .iter()
                .map(|p| {
                    let link = v.new_link(SOURCE, p, "", None, style).unwrap();
                    if embed { format!("!{link}") } else { link }
                })
                .collect::<Vec<_>>();
            assert_eq!(edit.text, expected.join("\n"));
            let parsed = links(&edit.text);
            assert_eq!(parsed.len(), 4);
            assert_eq!(v.resolve(SOURCE, &parsed[0]).as_deref(), Some(other));
            assert_eq!(v.resolve(SOURCE, &parsed[1]).as_deref(), Some(DEST));
        }
    }
    assert_eq!(fs::read(dir.path().join(SOURCE)).unwrap(), before);
}

#[test]
fn tree_drop_rejects_partial_results_and_preserves_a_table_cell() {
    let (dir, v) = fixture();
    let src = "---\na: 1\n---\n\n| A | B |\n| --- | --- |\n| Here | Y |\n\n~~~\ncode\n~~~\n[[Old]]";
    let at = src.find("Here").unwrap() + 2;
    let drop = |i, paths: &[&str]| {
        v.drop_document_links(SOURCE, src, i, paths, LinkFormat::default(), false)
    };
    let paths = [DEST, "Темы/Фото 1.png"];
    let edit = drop(at, &paths).unwrap();
    assert_eq!(edit.range, at..at);
    assert!(!edit.text.contains('\n'));
    assert_eq!(links(&edit.text).len(), 2);
    for marker in ["a: 1", "code", "Old"] {
        assert!(drop(src.find(marker).unwrap(), &paths).is_err());
    }
    assert!(drop(at, &[DEST, DEST]).is_err());
    assert!(drop(at, &[DEST, "Темы/"]).is_err());
    fs::remove_file(dir.path().join(paths[1])).unwrap();
    assert!(drop(at, &paths).is_err());
}
