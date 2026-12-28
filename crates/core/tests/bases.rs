use std::fs;
use vault::Vault;

fn sample(source: &str) -> (tempfile::TempDir, Vault) {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("Таблица.base"), source).unwrap();
    for (name, n, count, status) in [
        ("A", 10, 2, "новое"),
        ("B", 2, 3, "новое"),
        ("C", 7, 1, "готово"),
        ("D", 9, 0, "ожидание"),
    ] {
        fs::write(d.path().join(format!("{name}.md")),format!("---\nцена: {n}\nшт: {count}\nstatus: {status}\nМоя метка: \"007\"\ntags: [проект, тест]\n---\nТекст")).unwrap()
    }
    let v = Vault::open(d.path()).unwrap();
    (d, v)
}

#[test]
fn formulas_are_typed_lazy_and_scoped_to_view() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  сумма: 'цена * шт'
  итог: 'if(шт > 0, (formula.сумма / шт).toFixed(2) + " ₽", "нет")'
  метка: 'note["Моя метка"] + "-" + file.basename.lower()'
  bad: 'formula.loop'
  loop: 'formula.bad'
properties:
  formula.итог:
    displayName: "За штуку"
views:
  - type: table
    name: Цены
    order: [file.name, formula.сумма, formula.итог, formula.метка]
    filters: 'tags.contains("тест") && !status.isEmpty()'
  - type: table
    name: Отбор
    filters: 'formula.сумма >= 7 && (status == "готово" || formula.сумма > 10)'
    order: [file.name, formula.сумма]
  - type: table
    name: Цикл
    order: [formula.bad]
"#;
    let (dir, v) = sample(source);
    let doc = v.base("Таблица.base", 0, || false).unwrap();
    assert_eq!(doc.views, ["Цены", "Отбор", "Цикл"]);
    let mut table = doc.table.unwrap();
    assert_eq!(table.headers, ["Имя", "сумма", "За штуку", "метка"]);
    assert_eq!(table.rows.len(), 4);
    assert_eq!(table.rows[0].cells, ["A", "20", "10.00 ₽", "007-a"]);
    assert_eq!(table.rows[3].cells, ["D", "0", "нет", "007-d"]);
    table.sort(Some(1), false);
    assert_eq!(
        table
            .rows
            .iter()
            .map(|r| r.cells[1].as_str())
            .collect::<Vec<_>>(),
        ["0", "6", "7", "20"]
    );
    let filtered = v.base("Таблица.base", 1, || false).unwrap().table.unwrap();
    assert_eq!(filtered.rows.len(), 2);
    assert_eq!(filtered.rows[1].cells, ["C", "7"]);
    let cycle = v.base("Таблица.base", 2, || false).unwrap();
    assert!(cycle.table.unwrap_err().contains("Циклическая"));
    assert_eq!(cycle.source, source);
    assert_eq!(
        fs::read_to_string(dir.path().join("Таблица.base")).unwrap(),
        source
    )
}

#[test]
fn group_by_formula_and_numeric_order_survive_header_click() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  bucket: 'if(status == "новое", 2, 10)'
  сумма: 'цена * (шт + 1) - 1'
views:
  - type: table
    name: Группы
    groupBy:
      property: formula.bucket
      direction: DESC
    order: [file.basename, цена, formula.сумма]
"#;
    let (_d, v) = sample(source);
    let mut t = v.base("Таблица.base", 0, || false).unwrap().table.unwrap();
    assert_eq!(t.group_label.as_deref(), Some("bucket"));
    assert_eq!(t.rows[0].group.as_deref(), Some("10"));
    assert_eq!(t.rows[3].group.as_deref(), Some("2"));
    t.sort(Some(1), false);
    assert_eq!(
        t.rows
            .iter()
            .map(|r| r.cells[1].as_str())
            .collect::<Vec<_>>(),
        ["7", "9", "2", "10"]
    );
    assert_eq!(t.rows[3].cells[2], "29");
    t.sort(Some(1), true);
    assert_eq!(t.rows[0].cells[1], "9");
    assert_eq!(t.rows[2].cells[1], "10");

    let mixed = source
        .replace("2, 10)", "1, 1.0)")
        .replace("    order:", "    summaries: {цена: Sum}\n    order:");
    let mut table = v.base_source(mixed, 0, || false).unwrap().table.unwrap();
    assert_eq!(table.summaries.len(), 1);
    assert_eq!(table.summaries[&0][1], "Sum · 28");
    table.sort(Some(1), true);
    assert!(table.rows.iter().all(|r| r.same_group(&table.rows[0])));
}

#[test]
fn unknown_functions_invalid_numbers_and_depth_return_source() {
    for code in [
        "file.open()",
        "formula.нет",
        "цена / 0",
        "if(true)",
        "1 +",
        "1e999",
        "цена.toFixed(999)",
        "this.file.unsupported",
        &"(".repeat(80),
    ] {
        let source = format!(
            "formulas:\n  x: '{code}'\nviews:\n  - type: table\n    name: X\n    order: [formula.x]"
        );
        let (_d, v) = sample(&source);
        let doc = v.base("Таблица.base", 0, || false).unwrap();
        assert!(doc.table.is_err(), "{code}");
        assert_eq!(doc.source, source);
    }
}

#[test]
fn explicit_groups_filter_before_limit_and_keep_summaries() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  категория: 'if(status == "ожидание", null, status)'
  done: 'status == "готово"'
views:
  - type: table
    name: Выбор
    groupBy: {property: formula.категория, direction: DESC}
    groupOrder: [null, новое]
    sort: [{property: цена, direction: ASC}]
    order: [file.name, цена, formula.done, шт]
    summaries: {file.name: Filled, цена: Sum, formula.done: Unchecked, шт: Median}
    limit: 3
  - type: table
    name: Скрытые
    groupBy: {property: status}
    groupOrder: []
  - type: table
    name: Все
    order: [цена, шт, status, formula.done, formula.категория]
    summaries: {цена: Average, шт: Range, status: Unique, formula.done: Checked, formula.категория: Empty}
  - type: table
    name: Первые
    order: [file.name]
    sort: [{property: шт, direction: DESC}]
    limit: 2
"#;
    let (d, v) = sample(source);
    let load = |i| v.base("Таблица.base", i, || false).unwrap().table.unwrap();
    let mut t = load(0);
    assert_eq!(
        t.rows.iter().map(|r| &r.cells[0]).collect::<Vec<_>>(),
        ["D", "B", "A"]
    );
    assert_eq!(
        t.summaries[&1],
        ["Filled · 2", "Sum · 12", "Unchecked · 2", "Median · 2.5"]
    );
    assert_eq!(t.summaries[&0][1], "Sum · 9");
    t.sort(Some(1), true);
    assert_eq!(
        t.rows.iter().map(|r| &r.cells[0]).collect::<Vec<_>>(),
        ["D", "A", "B"]
    );
    assert!(load(1).rows.is_empty());
    assert_eq!(
        load(2).summaries[&0],
        [
            "Average · 7",
            "Range · 3",
            "Unique · 3",
            "Checked · 1",
            "Empty · 1"
        ]
    );
    assert_eq!(
        load(3).rows.iter().map(|r| &r.cells[0]).collect::<Vec<_>>(),
        ["B", "A"]
    );
    assert_eq!(
        fs::read_to_string(d.path().join("Таблица.base")).unwrap(),
        source
    )
}

#[test]
fn list_markers_and_card_covers_use_only_local_images() {
    use vault::bases::{Cover, Marker, Presentation};
    let source = r##"filters: 'file.ext == "md"'
views:
  - type: list
    name: Список
    indentProperties: false
    markers: numbers
    separator: " · "
    order: [file.name, cover]
  - type: cards
    name: Карточки
    image: note.cover
    imageFit: contain
    cardSize: 170
    imageAspectRatio: 1.5
    order: [file.name]
  - type: table
    name: Даты
    order: [start, end]
    summaries: {start: Earliest, end: Latest}
"##;
    let (d, _) = sample(source);
    for (p, s) in [
        ("A", "[[обложка.svg]]"),
        ("B", "#Ac01bD"),
        ("C", "https://example.org/a.png"),
        ("D", "../нет.png"),
    ] {
        fs::write(
            d.path().join(format!("{p}.md")),
            format!("---\ncover: \"{s}\"\nstart: 2026-01-03\nend: 2026-09-10\n---"),
        )
        .unwrap();
    }
    fs::write(d.path().join("обложка.svg"), "test").unwrap();
    let v = Vault::open(d.path()).unwrap();
    let load = |i| v.base("Таблица.base", i, || false).unwrap().table.unwrap();
    assert_eq!(
        load(0).presentation,
        Presentation::List {
            marker: Marker::Number,
            indent: false,
            separator: " · ".into()
        }
    );
    let cards = load(1);
    assert_eq!(
        cards.presentation,
        Presentation::Cards {
            width: 170.,
            aspect: 1.5,
            contain: true
        }
    );
    assert_eq!(
        cards.rows[0].cover,
        Some(Cover::Image("обложка.svg".into()))
    );
    assert_eq!(cards.rows[1].cover, Some(Cover::Color(0xac01bd)));
    assert_eq!(cards.rows[2].cover, Some(Cover::Unavailable));
    assert_eq!(cards.rows[3].cover, Some(Cover::Unavailable));
    assert_eq!(
        load(2).summaries[&0],
        ["Earliest · 2026-01-03", "Latest · 2026-09-10"]
    );
}

#[test]
fn rename_preserves_unrelated_yaml_and_rejects_stale_review() {
    for spelling in ["Море", "'Море'", "\"Море\""] {
        let raw = format!(
            "\u{feff}# Проверка\r\nfuture: {{nested: [1, 2]}}\r\nproperties: {{цена: {{unit: руб}}}}\r\nviews:\r\n  - type: table\r\n    name: {spelling} # оставить\r\n  - type: cards\r\n    name: Берег\r\n    next: 34"
        );
        let (dir, v) = sample(&raw);
        let path = "Таблица.base";
        let f = dir.path().join(path);
        let doc = v.base(path, 0, || false).unwrap();
        let plan = v.plan_base_rename(path, &doc, "Волна: #1").unwrap();
        assert_eq!(
            plan.fields(),
            ["future", "properties.цена.unit", "views[1].next"]
        );
        assert!(v.apply_base_rename(&plan, false).is_err());
        assert_eq!(fs::read(&f).unwrap(), raw.as_bytes());
        assert!(v.plan_base_rename(path, &doc, "Берег").is_err());
        let (_other, v2) = sample(&raw);
        assert!(v2.apply_base_rename(&plan, true).is_err());
        fs::write(&f, format!("{raw} ")).unwrap();
        assert!(v.apply_base_rename(&plan, true).is_err());
        assert_eq!(fs::read_to_string(&f).unwrap(), format!("{raw} "));
        fs::write(&f, &raw).unwrap();
        v.apply_base_rename(&plan, true).unwrap();
        assert_eq!(
            fs::read_to_string(&f).unwrap(),
            raw.replace(spelling, "\"Волна: #1\"")
        );
        assert!(v.apply_base_rename(&plan, true).is_err());
    }
}

#[test]
fn rename_rejects_ambiguous_yaml() {
    for raw in [
        "views: [{type: table, name: abc, name: def}]",
        "views:\n  - type: table\n    name: |\n      abc\n",
        "views:\r\n  - type: table\n    name: abc",
        "title: &name abc\nviews: [{type: table, name: *name}]",
    ] {
        let (dir, v) = sample(raw);
        let path = "Таблица.base";
        let doc = v.base(path, 0, || false).unwrap();
        assert!(v.plan_base_rename(path, &doc, "new").is_err(), "{raw}");
        assert_eq!(fs::read_to_string(dir.path().join(path)).unwrap(), raw);
    }
}

#[test]
fn rename_moves_only_matching_view_positions_to_new_revision() {
    let raw = "views:\n  - type: table\n    name: One\n    order: [file.name, цена]\n  - type: table\n    name: Two\n    order: [цена, file.name]\n";
    let (dir, v) = sample(raw);
    let path = "Таблица.base";
    let first = v.base(path, 0, || false).unwrap();
    let second = v.base(path, 1, || false).unwrap();
    let plan = v.plan_base_rename(path, &first, "Порт").unwrap();
    let mut closed = vault::BaseState {
        path: path.into(), view: 0, active: false, position: None,
        view_name: first.saved_view_name().map(str::to_owned),
    };
    plan.migrate_position(&mut closed);
    assert_eq!(closed.view_name.as_deref(), Some("Порт"));
    let mut state = vault::BaseState {
        view_name: None,
        path: path.into(),
        view: 1,
        active: false,
        position: second.position(Some((1, true)), 0, [11, 25]),
    };
    let old = state.position.clone();
    for (name, index) in [("Other.base", 1), (path, 0)] {
        let mut unrelated = state.clone();
        unrelated.path = name.into();
        unrelated.view = index;
        plan.migrate_position(&mut unrelated);
        assert_eq!(unrelated.position, old);
    }
    v.apply_base_rename(&plan, true).unwrap();
    plan.migrate_position(&mut state);
    let mut now = v.base(path, 1, || false).unwrap();
    assert!(now.restore_position(old).is_none());
    let saved = now.restore_position(state.position.clone()).unwrap();
    assert_eq!((saved.sort, saved.scroll), (Some((1, true)), [11, 25]));
    fs::write(
        dir.path().join(path),
        plan.preview()
            .replace("[цена, file.name]", "[file.name, цена]"),
    )
    .unwrap();
    let mut changed = v.base(path, 1, || false).unwrap();
    assert!(changed.restore_position(state.position).is_none());
}

#[test]
fn view_links_are_scoped_to_the_base_and_saved_sources() {
    use vault::bases::view_fragment;
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let yaml = "views:\n - {type: table, name: A}\n - {type: list, name: 'Порт #1'}";
    for dir in ["one", "two"] {
        fs::create_dir(root.join(dir)).unwrap();
        fs::write(root.join(dir).join("A B.base"), yaml).unwrap();
    }
    let body = "---\r\nref: '[[one/A B.base#Порт #1]]'\r\n---\r\n![[./A B.base#Порт #1|link]]\n[caption](A%20B.base#Порт%20%231)\n[[../two/A B.base#Порт #1]] [[./A B.base#A]] [[./A B.base]]\n`[[./A B.base#Порт #1]]`\n~~~\n[[./A B.base#Порт #1]]\n~~~";
    fs::write(root.join("one/N.md"), body).unwrap();
    let canvas = r##"{"nodes":[{"id":"f","type":"file","file":"one/A B.base","subpath":"#Порт #1","x":0,"y":0,"width":200,"height":120},{"id":"t","type":"text","text":"![[one/A B.base#Порт #1]]","x":10,"y":0,"width":200,"height":120}],"edges":[]}"##;
    fs::write(root.join("Board.canvas"), canvas).unwrap();
    fs::write(root.join("Bad.canvas"), "{").unwrap();
    let v = Vault::open(root).unwrap();
    let path = "one/A B.base";
    let name = "Порт #1";
    assert_eq!(
        view_fragment("A.base#Порт%20%231|caption")
            .unwrap()
            .as_deref(),
        Some(name)
    );
    let report = v.base_view_links(path, name, || false).unwrap();
    assert_eq!(
        (report.count, report.ambiguous, report.skipped),
        (4, 1, 1),
        "{report:?}"
    );
    assert!(report.locations[0].ends_with("строка 2"));
    assert!(report.locations[1].ends_with("строка 4"));
    assert!(report.locations[2].ends_with("неоднозначный путь"));
    assert!(report.locations[3].ends_with("карточка f"));
    assert_eq!(report.hits.len(), report.locations.len());
    let first = &report.hits[0];
    assert_eq!(first.path, "one/N.md");
    assert_eq!(first.kind, "markdown");
    assert!(!first.revision.is_empty());
    assert_eq!(first.revision, report.hits[1].revision);
    let row = body.lines().nth(first.line.unwrap() - 1).unwrap();
    let start = first.byte_column.unwrap();
    assert_eq!(&row[start..start + first.byte_length.unwrap()], "one/A B.base#Порт #1");
    assert_eq!(first.excerpt, row);
    assert!(report.hits[2].ambiguous);
    let file = &report.hits[3];
    assert_eq!(file.kind, "canvasFile");
    assert_eq!(file.node.as_deref(), Some("f"));
    assert_eq!(file.byte_column, None);
    let text = &report.hits[4];
    assert_eq!(text.kind, "canvasText");
    assert_eq!(text.node.as_deref(), Some("t"));
    assert_eq!(text.revision, file.revision);
    assert_eq!(text.byte_column, Some(3));
    let english: Vec<_> = report.display_locations_in(vault::UiLanguage::En).collect();
    assert!(english[0].starts_with("one/N.md · line 2 · offset "));
    assert!(english[0].ends_with(row));
    assert!(english[2].contains("ambiguous path"));
    assert_eq!(english[3], "Board.canvas · card f");
    assert!(english[4].contains("card t · line 1 · offset 3 bytes"));
    assert!(v.base_view_links(path, name, || true).is_err());
    let (index, doc) = v.base_selected(path, 0, Some(name), || false).unwrap();
    assert_eq!(index, 1);
    assert_eq!(doc.views[index], name);
    assert_eq!(doc.view_kind(0), Some("table"));
    assert_eq!(doc.view_kind(index), Some("list"));
    assert_eq!(doc.view_kind(2), None);
    assert!(v.base_selected(path, 0, Some("missing"), || false).is_err());
    fs::write(root.join(path), yaml.replace("name: A", "name: 'Порт #1'")).unwrap();
    assert!(v.base_selected(path, 0, Some(name), || false).is_err());
    assert_eq!(fs::read_to_string(root.join("one/N.md")).unwrap(), body);
    assert_eq!(
        fs::read_to_string(root.join("Board.canvas")).unwrap(),
        canvas
    );
}

#[test]
fn embedded_files_and_fences_use_the_containing_note_and_preserve_sources() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("Проект");
    fs::create_dir(&dir).unwrap();
    let source = r#"filters: 'file.folder == this.file.folder && file.ext == "md"'
formulas:
  owner: this.file.name
  project: this.Проект
views:
  - type: table
    name: Порт
    order: [file.name,formula.owner,formula.project]
  - type: list
    name: Все дела
    order: [formula.owner]"#;
    let note = format!(
        "---\nПроект: Север\n---\n![[Дела.base#Все дела|Список]]\n![](Дела.base#%D0%9F%D0%BE%D1%80%D1%82)\n~~~base\n{source}\n~~~\n`![[Дела.base]]`\n~~~text\n![[Дела.base]]\n~~~\n![[Дела.base#Нет]]\n![[Нет.base]]"
    );
    fs::write(dir.join("Дела.base"), source).unwrap();
    fs::write(dir.join("План.md"), &note).unwrap();
    fs::write(d.path().join("Дом.md"), "![[Проект/План]]").unwrap();
    let v = Vault::open(d.path()).unwrap();
    let direct = v
        .base("Проект/Дела.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    assert_eq!(direct.rows[0].cells[1], "Дела.base");
    for name in ["Проект/План.md", "Дом.md"] {
        let entries = v
            .reading(name)
            .unwrap()
            .into_iter()
            .filter_map(|l| l.base)
            .collect::<Vec<_>>();
        assert_eq!(entries.len(), 5, "{entries:?}");
        for (n, item) in entries.iter().take(3).enumerate() {
            let (path, index, doc) = item.load(&v, None, || false).unwrap();
            assert_eq!(path.is_some(), n != 2);
            assert_eq!(index, usize::from(n == 0));
            let table = doc.table.unwrap();
            assert_eq!(table.rows.len(), 1, "{table:?}");
            assert_eq!(table.rows[0].cells[usize::from(n != 0)], "План.md");
            if n != 0 {
                assert_eq!(table.rows[0].cells[2], "Север")
            }
            assert!(item.load(&v, None, || true).is_err());
            assert_eq!(item.load(&v, Some(1), || false).unwrap().1, 1);
        }
        for item in &entries[3..] {
            assert!(item.load(&v, None, || false).is_err());
        }
    }
    assert_eq!(fs::read_to_string(dir.join("План.md")).unwrap(), note);
    assert_eq!(fs::read_to_string(dir.join("Дела.base")).unwrap(), source);
}

#[test]
fn new_base_index_and_no_replace() {
    let d = tempfile::tempdir().unwrap();
    let mut v = Vault::open(d.path()).unwrap();
    fs::write(d.path().join("Занято.base"), "оригинал").unwrap();
    for invalid in [
        "Занято.base",
        "Карта.canvas",
        "../Вне.base",
        ".obsidian/Х.base",
        "Нет/Х.base",
    ] {
        assert!(v.create_base(invalid).is_err());
        assert!(!v.is_base(invalid))
    }
    assert_eq!(
        fs::read_to_string(d.path().join("Занято.base")).unwrap(),
        "оригинал"
    );
    v.create_folder("Отдел").unwrap();
    let path = "Отдел/Планы.BASE";
    v.create_base(path).unwrap();
    assert!(v.create_base(path).is_err());
    for tree in [&v, &Vault::open(d.path()).unwrap()] {
        assert!(tree.is_base(path));
        assert_eq!(
            tree.base_target("Старт.md", "Планы.BASE").unwrap().unwrap(),
            path
        );
        let doc = tree.base(path, 0, || false).unwrap();
        assert_eq!(doc.views, ["Таблица"]);
        assert_eq!(doc.table.unwrap().headers, ["Имя"]);
    }
}
#[test]
fn new_embed_resolves_ambiguous_names_without_modifying_host() {
    use vault::{LinkFormat, LinkPath};
    for markdown in [false, true] {
        for format in [LinkPath::Shortest, LinkPath::Relative, LinkPath::Vault] {
            let d = tempfile::tempdir().unwrap();
            let raw = "\u{feff}---\r\nПоле: 12\r\n---\r\nПривет мир\r\n";
            let host = "Старт.md";
            fs::write(d.path().join(host), raw).unwrap();
            let mut v = Vault::open(d.path()).unwrap();
            v.create_folder("Отдел").unwrap();
            v.create_base("План 1.base").unwrap();
            let n = v.read(host).unwrap();
            let name = "Отдел/План 1.base";
            let at = n.text.find(" мир").unwrap();
            let link = v
                .create_embedded_base(
                    name,
                    &n,
                    &n.text,
                    at,
                    LinkFormat {
                        markdown,
                        path: format,
                    },
                )
                .unwrap();
            assert!(link.starts_with("\n![") && link.ends_with('\n'));
            let mut draft = n.text.clone();
            draft.insert_str(at, &link);
            let page = v.reading_buffer(n, draft).unwrap();
            let embed = page.lines.iter().find_map(|r| r.base.as_ref()).unwrap();
            assert_eq!(
                embed.load(&v, None, || false).unwrap().0.as_deref(),
                Some(name)
            );
            assert_eq!(fs::read_to_string(d.path().join(host)).unwrap(), raw);
        }
    }
}
#[test]
fn rejected_embed_leaves_no_file_or_index_entry() {
    let d = tempfile::tempdir().unwrap();
    let host = "Старт.md";
    fs::write(
        d.path().join(host),
        "---\nx: 1\n---\n~~~rust\nlet a = 1;\n~~~\nМоре",
    )
    .unwrap();
    let mut v = Vault::open(d.path()).unwrap();
    let n = v.read(host).unwrap();
    for (name, at) in [
        ("X.base", 1),
        ("X.base", n.text.find("let").unwrap()),
        ("X.base", n.text.len() - 1),
        ("Нельзя#Вид.base", n.text.len()),
    ] {
        assert!(
            v.create_embedded_base(name, &n, &n.text, at, Default::default())
                .is_err()
        );
        assert!(!d.path().join(name).exists());
        assert!(!v.is_base(name));
        assert!(v.base_target(host, name).is_none());
    }
    fs::write(d.path().join(host), "изменено").unwrap();
    assert!(
        v.create_embedded_base("X.base", &n, &n.text, n.text.len(), Default::default())
            .is_err()
    );
    assert!(!d.path().join("X.base").exists());
    assert!(v.base_target(host, "X.base").is_none());
}

#[test]
fn row_watch_catches_hidden_and_metadata_preserving_changes() {
    let (d, v) = sample(
        r#"views:
  - type: table
    name: Цены
    filters: 'цена > 9'
    order: [file.name, цена]
  - type: list
    name: Теги
    filters: 'file.hasTag("север")'
  - type: table
    name: Имена
    order: [file.name]
"#,
    );
    let load = |i| v.base("Таблица.base", i, || false).unwrap();
    let doc = load(0);
    assert_eq!(doc.table.unwrap().rows.len(), 1);
    let names = load(2);
    assert!(!doc.rows_watch.changed(&v, || false));
    let path = d.path().join("B.md");
    let raw = fs::read_to_string(&path).unwrap();
    fs::write(&path, raw.replace("цена: 2", "цена: 22")).unwrap();
    assert!(!doc.rows_watch.changed(&v, || true));
    assert!(doc.rows_watch.changed(&v, || false));
    assert_eq!(load(0).table.unwrap().rows.len(), 2);
    fs::write(&path, format!("{raw}\n#запад")).unwrap();
    let tags = load(1);
    assert!(tags.table.unwrap().rows.is_empty());
    assert!(!tags.rows_watch.changed(&v, || false));
    let time = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, format!("{raw}\n#север")).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    assert!(tags.rows_watch.changed(&v, || false));
    assert_eq!(load(1).table.unwrap().rows[0].path, "B.md");
    assert!(!names.rows_watch.changed(&v, || false));
    let before = load(0);
    fs::write(&path, [0xff, 0xff]).unwrap();
    assert!(before.rows_watch.changed(&v, || false));
    let broken = load(0);
    assert_eq!(broken.table.unwrap().skipped, 1);
    assert!(!broken.rows_watch.changed(&v, || false));
    fs::write(&path, raw).unwrap();
    assert!(broken.rows_watch.changed(&v, || false));
}

#[test]
fn host_yaml_is_tracked_even_if_only_this_uses_it() {
    let (d, v) = sample("views: []");
    let path = d.path().join("A.md");
    let raw = "---\nГород: Псков\n---\n~~~base\nviews:\n  - type: table\n    name: Вид\n    order: [file.name, this.Город]\n~~~";
    fs::write(&path, raw).unwrap();
    let block = v
        .reading("A.md")
        .unwrap()
        .into_iter()
        .find_map(|l| l.base)
        .unwrap();
    let doc = block.load(&v, None, || false).unwrap().2;
    assert!(!doc.rows_watch.changed(&v, || false));
    fs::write(&path, raw.replace("Псков", "Тула")).unwrap();
    assert!(doc.rows_watch.changed(&v, || false));
    assert_eq!(
        block
            .load(&v, None, || false)
            .unwrap()
            .2
            .table
            .unwrap()
            .rows[0]
            .cells[1],
        "Тула"
    );
}

#[test]
fn live_bases_hide_only_complete_standalone_definitions() {
    use vault::bases::{Embed, live_bases};
    let text = "---\n![[X.base]]\n---\nЖ\n![[Таблица.base#Вид]]\n![](A%20B.base)\n~~~base\nviews: []\n~~~\n```md\n![[X.base]]\n```\n![[Y.base]] хвост\n```base\nviews: []";
    for nl in ["\n", "\r\n"] {
        let src = text.replace('\n', nl);
        let bases = live_bases(&src);
        assert_eq!(bases.len(), 3, "{bases:?}");
        assert_eq!(&src[bases[0].range.clone()], "![[Таблица.base#Вид]]");
        assert!(
            matches!(bases[0].bind("Я.md"),Embed::File{from,link} if from=="Я.md" && link=="Таблица.base#Вид")
        );
        assert_eq!((bases[2].first, bases[2].last), (6, 8));
        assert_eq!(
            &src[bases[2].range.clone()],
            ["~~~base", "views: []", "~~~"].join(nl)
        );
    }
}

#[test]
fn saved_base_identity_tracks_literal_unique_names_and_discards_stale_positions() {
    let path = "Таблица.base";
    let a = "  - type: table\n    name: 'Проект | A'\n    order: [file.name]\n";
    let b = "  - type: table\n    name: B\n    order: [file.name]\n";
    let (dir, vault) = sample(&format!("views:\n{a}{b}"));
    let first = vault.base(path, 0, || false).unwrap();
    assert_eq!(first.saved_view_name(), Some("Проект | A"));
    assert_eq!(first.link_name(), None);
    let pos = first.position(None, 0, [0, 25]).unwrap();
    fs::write(dir.path().join(path), format!("views:\n{b}{a}")).unwrap();
    let (index, mut now) = vault.refresh_base(path, 0, first.saved_view_name(), || false).unwrap();
    assert_eq!(index, 1);
    assert_eq!(now.saved_view_name(), first.saved_view_name());
    assert!(now.restore_position(Some(pos)).is_none());
    fs::write(dir.path().join(path), format!("views:\n{a}{a}")).unwrap();
    assert!(vault.base_selected(path, 0, first.saved_view_name(), || false).is_err());
    assert_eq!(vault.base(path, 0, || false).unwrap().saved_view_name(), None);
    let legacy: vault::BaseState = serde_json::from_str(
        r#"{"path":"Таблица.base","view":0,"active":false}"#,
    ).unwrap();
    assert!(legacy.view_name.is_none());
}
