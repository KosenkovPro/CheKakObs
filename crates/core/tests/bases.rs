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
fn patterns_keep_their_type_in_lists_and_conditions() {
    let (_dir, vault) = sample(
        r#"filters: 'file.basename == "A"'
formulas:
  pick: 'if(note.шт == 2, /a/gi, /z/)'
  typed: 'formula.pick.isType("regexp")'
  string: 'formula.pick.isType("string")'
  raw: 'formula.pick.toString()'
  changed: '"Aba".replace(formula.pick, "-")'
  found: '[/a/, /z/].filter(value.matches("abc")).length'
  distinct: '[/a/, "/a/", /a/].unique().length'
  indexed: '[/a/, /z/][1].matches("z")'
views:
  - type: table
    order: [formula.typed, formula.string, formula.raw, formula.changed, formula.found, formula.distinct, formula.indexed]
"#,
    );
    let table = vault
        .base("Таблица.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    assert_eq!(
        table.rows[0].cells,
        ["true", "false", "/a/gi", "-b-", "1", "2", "true"]
    );
}

#[test]
fn named_patterns_in_filters_and_calculated_columns() {
    let (_dir, vault) = sample(
        r#"filters: 'formula.alias.matches(file.basename)'
formulas:
  letter: '/^a$/i'
  alias: 'formula.letter'
  digits: '/([0-9]+)/g'
  numbers: 'formula.digits'
  matched: 'formula.numbers.matches("x42")'
  swapped: '"x42y7".replace(formula.numbers, "<$1>")'
  my delimiter: '/:/'
  parts: '"a:b:c".split(formula["my delimiter"]).join("|")'
views:
  - type: table
    order: [formula.digits, formula.matched, formula.swapped, formula.parts]
"#,
    );
    let table = vault
        .base("Таблица.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    assert_eq!(table.rows.len(), 1);
    assert_eq!(
        table.rows[0].cells,
        ["/([0-9]+)/g", "true", "x<42>y<7>", "a|b|c"]
    );
}

#[test]
fn language_change_invalidates_only_localized_formula_views() {
    let source = r#"formulas:
  month: 'date("2025-05-27").format("D MMMM")'
views:
  - type: table
    order: [formula.month]
  - type: table
    order: [file.name]
"#;
    let (_dir, vault) = sample(source);
    let worker = vault.clone();
    vault.set_base_language(vault::UiLanguage::En);
    let dates = worker.base("Таблица.base", 0, || false).unwrap();
    let names = worker.base("Таблица.base", 1, || false).unwrap();
    assert_eq!(dates.table.as_ref().unwrap().rows[0].cells[0], "27 May");
    vault.set_base_language(vault::UiLanguage::Ru);
    assert!(dates.rows_watch.changed_for_export(&worker, || false));
    assert!(!names.rows_watch.changed_for_export(&worker, || false));
    let refreshed = worker.base("Таблица.base", 0, || false).unwrap();
    assert_eq!(refreshed.table.unwrap().rows[0].cells[0], "27 мая");
}

#[test]
fn file_results_and_property_urls_keep_cell_targets_separate_from_text() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let original = r#"---
sites:
  - 'https://EXAMPLE.org/a,b#p'
  - '[[B#Part|Local]]'
  - '[Сайт](https://example.org/page?q=a,b)'
  - '<https://example.org/>'
ignore:
  - 'see https://example.org/'
  - 'https://example.org/ more text'
  - '![img](https://example.org/image.png)'
  - '[secret](https://user:pass@example.org/)'
  - 'javascript:alert(1)'
  - '[file](file:///tmp/test)'
---
[[B#Part]]
"#;
    fs::write(root.join("A#1.md"), original).unwrap();
    fs::write(root.join("B.md"), "# Part").unwrap();
    fs::write(
        root.join("Links.base"),
        r#"filters: 'file.basename == "A#1"'
formulas:
  own: 'file'
  other: 'link("B#Part").asFile()'
  many: '[file, [formula.other, file("missing")]]'
  text: 'formula.other.path'
views:
  - type: table
    name: Links
    order: [note.sites, note.ignore, formula.own, formula.other, formula.many, formula.text]
"#,
    )
    .unwrap();
    let vault = Vault::open(root).unwrap();
    let table = vault
        .base("Links.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    let row = &table.rows[0];
    let sites = &row.link_cells[&0];
    assert_eq!(sites.len(), 4);
    assert_eq!(sites[0].path, "https://example.org/a,b#p");
    assert_eq!(sites[1].path, "B.md");
    assert_eq!(sites[1].fragment, "#Part");
    assert_eq!(sites[2].path, "https://example.org/page?q=a,b");
    assert_eq!(sites[3].path, "https://example.org/");
    assert!(sites[0].web && !sites[1].web && sites[2].web && sites[3].web);
    assert!(!row.link_cells.contains_key(&1));
    for (col, path) in [(2, "A#1.md"), (3, "B.md")] {
        let link = &row.link_cells[&col][0];
        assert!(!link.web && link.available && link.fragment.is_empty());
        assert_eq!(link.path, path);
    }
    assert_eq!(row.link_cells[&4].len(), 2);
    assert_eq!(row.link_cells[&4][1].path, "B.md");
    assert!(!row.link_cells.contains_key(&5));
    let record = row.query_record(0);
    assert_eq!(record["index"], 0);
    assert_eq!(record["cellLinks"]["0"][1]["fragment"], "#Part");
    assert_eq!(record["cellLinks"]["0"][2]["web"], true);
    assert_eq!(record["cellLinks"]["2"][0]["path"], "A#1.md");
    assert!(record["propertyPresent"][2].is_null());
    assert_eq!(fs::read_to_string(root.join("A#1.md")).unwrap(), original);
}

#[test]
fn transformed_addresses_keep_exact_file_and_fragment() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("Имя#100%25.md"), "[[B#Part]]\n[[B#^anchor]]").unwrap();
    fs::write(root.join("B.md"), "# Part\nText ^anchor").unwrap();
    fs::write(root.join("Links.base"), r##"filters: 'file.basename == "Имя#100%25"'
formulas:
  own: 'link(file, "source")'
  target: 'file.links.filter(value.fragment == "#Part").unique().sort()[0]'
  renamed: 'link(formula.target, "caption")'
  incoming: 'formula.target.asFile().backlinks.filter(value.endsWith(".md"))'
  compatible: 'file.links.contains("B.md#Part") && "B.md#Part" == formula.target && formula.target == formula.renamed'
  points: 'file.hasLink(formula.target) && formula.incoming[0].linksTo(formula.renamed)'
  blocks: 'file.links.filter(value.fragment == "#^anchor").map(link(value, "block"))'
views:
  - type: table
    name: Links
    order: [formula.own, formula.target, formula.renamed, formula.incoming, formula.compatible, formula.points, formula.blocks]
"##).unwrap();
    let vault = Vault::open(root).unwrap();
    let table = vault
        .base("Links.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    let row = &table.rows[0];
    assert_eq!(
        row.cells,
        [
            "source",
            "B.md#Part",
            "caption",
            "Имя#100%25.md",
            "true",
            "true",
            "block"
        ]
    );
    for i in [0, 3] {
        let link = &row.link_cells[&i][0];
        assert_eq!(link.path, "Имя#100%25.md");
        assert!(link.available && link.fragment.is_empty());
    }
    for (i, part) in [(1, "#Part"), (2, "#Part"), (6, "#^anchor")] {
        let link = &row.link_cells[&i][0];
        assert_eq!(link.path, "B.md");
        assert_eq!(link.fragment, part);
    }
}

#[test]
fn linked_file_formulas_watch_excluded_targets_and_reject_unknown_files() {
    let (dir, vault) = sample(
        r#"filters: 'file.basename == "A"'
formulas:
  other: 'link("[[B#Part]]", "alias").asFile()'
  price: 'formula.other.properties.цена'
  valid: 'formula.other.hasTag("тест") && formula.other.hasProperty("цена") && formula.other.inFolder("/")'
  points: 'link("B").linksTo(file) && file("B.md").hasLink(file.asLink())'
  list: 'formula.other.links.map(value.asFile().basename).join(",")'
  backlink: 'file("A").backlinks.contains("B.md")'
  absent: 'file("absent.md").isEmpty() && file("https://example.org").isEmpty()'
  alias: 'file(link("B")).asLink("See B")'
  equal: 'file(file) == file && formula.other.isType("file")'
views:
  - type: table
    name: Linked
    order: [formula.price, formula.valid, formula.points, formula.list, formula.backlink, formula.absent, formula.alias, formula.equal]
"#,
    );
    let path = dir.path().join("B.md");
    let original = "---\nцена: 27\ntags: [тест]\n---\n# Part\n[[A]]";
    fs::write(&path, original).unwrap();
    let doc = vault.base("Таблица.base", 0, || false).unwrap();
    let table = doc.table.unwrap();
    assert_eq!(table.rows.len(), 1);
    assert_eq!(
        table.rows[0].cells,
        ["27", "true", "true", "A", "true", "true", "See B", "true"]
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    fs::write(&path, original.replace("27", "28")).unwrap();
    assert!(doc.rows_watch.changed_for_export(&vault, || false));
}

#[test]
fn integral_precision_and_collection_arguments_in_bases() {
    let (dir, vault) = sample(
        r#"filters: 'file.basename == "A"'
formulas:
  fixed: 'note.cost.toFixed(note.precision)'
  rounded: '(-2.5).round()'
  first: '"Абв".slice(0.0, note.precision)'
  copy: '"x".repeat(note.precision)'
views:
  - type: table
    name: Numbers
    order: [formula.fixed, formula.rounded, formula.first, formula.copy]
"#,
    );
    let body = "---\ncost: 1.125\nprecision: 2.0\n---\n";
    fs::write(dir.path().join("A.md"), body).unwrap();
    let table = vault
        .base("Таблица.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    assert_eq!(table.rows[0].cells, ["1.13", "-2", "Аб", "xx"]);
    assert_eq!(fs::read_to_string(dir.path().join("A.md")).unwrap(), body);
}

#[test]
fn object_lists_and_escaped_text_in_formulas() {
    let (dir, vault) = sample(
        r#"filters: 'file.basename == "A"'
formulas:
  fields: 'note.stats.keys().sort().join(",")'
  total: 'note.stats.values().sum()'
  escaped: 'escapeHTML(note.caption)'
views:
  - type: table
    name: Stats
    order: [formula.fields, formula.total, formula.escaped]
"#,
    );
    fs::write(
        dir.path().join("A.md"),
        "---\nstats: {b: 3, a: 2}\ncaption: '<A&B>'\n---\n",
    )
    .unwrap();
    let table = vault
        .base("Таблица.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    assert_eq!(table.rows[0].cells, ["a,b", "5", "&lt;A&amp;B&gt;"]);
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
fn manual_list_groups_distinguish_commas_types_and_order() {
    use serde_json::json;
    use vault::bases::GroupChoices;
    let source = r#"filters: 'file.ext == "md"'
formulas:
  bucket: 'if(status == "новое", ["А, Б"], ["А", "Б"])'
views:
  - type: table
    name: Lists
    groupBy: {property: formula.bucket}
    groupOrder: [["А", "Б"], ["А, Б"]]
    order: [file.basename]
"#;
    let (_dir, v) = sample(source);
    let path = "Таблица.base";
    let doc = v.base(path, 0, || false).unwrap();
    let t = doc.table.as_ref().unwrap();
    assert_eq!(t.group_range(0), Some(0..2));
    assert_eq!(t.group_range(2), Some(2..4));
    assert_eq!(t.group_choices.index(&json!(["А, Б"])), Some(1));
    assert_eq!(t.group_choices.index(&json!(["Б", "А"])), None);
    assert_eq!(
        GroupChoices::invalid_entry(&[json!([2]), json!(["2"]), json!([2.0])]),
        Some(2)
    );
    assert_eq!(GroupChoices::invalid_entry(&[json!([["А"]])]), None);
    assert_eq!(
        GroupChoices::invalid_entry(&[
            json!({"a": [[2]], "b": "x"}),
            json!({"a": [["2"]], "b": "x"}),
            json!({"b": "x", "a": [[2.0]]}),
        ]),
        Some(2)
    );
    assert_eq!(
        GroupChoices::invalid_entry(&[json!([{"$icon":"star"}])]),
        Some(0)
    );
    let mut group = doc.grouping().unwrap();
    group.move_rank(doc.group_choices(), 0, 1).unwrap();
    let plan = v.plan_base_grouping(path, &doc, &group).unwrap();
    v.apply_base_rename(&plan, true).unwrap();
    let next = v.base(path, 0, || false).unwrap();
    assert!(next.grouping().unwrap() == group);
    assert!(matches!(
        next.table.unwrap().rows[0].path.as_str(),
        "A.md" | "B.md"
    ));
}

#[test]
fn nested_kanban_prepares_card_without_writing_it() {
    let (dir, vault) = sample(
        r#"filters: 'file.ext == "md"'
views:
  - type: kanban
    groupBy: {property: note.team.meta.labels}
    groupOrder: [["А, Б", "007", "true"], null]
    order: [file.basename]
"#,
    );
    let path = "Таблица.base";
    let doc = vault.base(path, 0, || false).unwrap();
    let ws = vault::Workspace {
        properties: true,
        new_note_folder: "/".into(),
        ..Default::default()
    };
    let plan = vault.plan_kanban_card(path, &doc, 0, &ws).unwrap();
    let props = vault::properties::property_values(plan.text()).unwrap();
    assert_eq!(
        props["team"]["meta"]["labels"],
        serde_json::json!(["А, Б", "007", "true"])
    );
    assert!(!dir.path().join(plan.path()).exists());
}

#[test]
fn kanban_list_card_preserves_string_tokens_and_rejects_mixed_values() {
    let source = r#"filters: 'file.ext == "md"'
views:
  - type: kanban
    name: Lists
    groupBy: {property: note.labels}
    groupOrder: [["А, Б", "007", "true"], [1, "x"], null]
    order: [file.basename]
"#;
    let (dir, mut v) = sample(source);
    let path = "Таблица.base";
    let doc = v.base(path, 0, || false).unwrap();
    let ws = vault::Workspace {
        properties: true,
        new_note_folder: "/".into(),
        ..Default::default()
    };
    let plan = v.plan_kanban_card(path, &doc, 0, &ws).unwrap();
    assert!(!dir.path().join(plan.path()).exists());
    assert!(v.plan_kanban_card(path, &doc, 1, &ws).is_err());
    assert!(doc.kanban_request(path, 0, 0).is_err());
    v.create_kanban_card(&plan).unwrap();
    let next = v.base(path, 0, || false).unwrap().table.unwrap();
    assert_eq!(next.rows[0].path, plan.path());
    assert_eq!(next.row_group_choice(0), Some(0));
}

#[test]
fn kanban_list_move_reviews_tokens_and_rechecks_revision() {
    let source = r#"filters: 'file.ext == "md"'
views:
  - type: kanban
    name: Lists
    groupBy: {property: note.labels}
    groupOrder: [["А, Б", "old"], ["А", "Б"], null, [1, "x"]]
    order: [file.basename]
"#;
    let path = "Board.base";
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Task.md");
    let original =
        "\u{feff}---\r\nlabels: [\"А, Б\", old] # keep\r\nother: 'yes'\r\n---\r\nBody\r\n";
    fs::write(&file, original).unwrap();
    fs::write(dir.path().join(path), source).unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let ws = v.workspace().unwrap();
    let doc = v.base(path, 0, || false).unwrap();
    assert!(v.plan_kanban_move(path, &doc, 0, 3, &ws).is_err());
    let plan = v.plan_kanban_move(path, &doc, 0, 1, &ws).unwrap();
    assert_eq!(plan.change_count(), 1);
    assert_eq!(plan.changes().next().unwrap().1[0]["key"], "labels");
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    plan.apply(&v, &ws).unwrap();
    let changed = fs::read_to_string(&file).unwrap();
    assert!(changed.starts_with("\u{feff}---\r\nlabels: "));
    assert!(changed.ends_with(" # keep\r\nother: 'yes'\r\n---\r\nBody\r\n"));
    let v = Vault::open(dir.path()).unwrap();
    let doc = v.base(path, 0, || false).unwrap();
    assert_eq!(doc.table.as_ref().unwrap().row_group_choice(0), Some(1));
    let clear = v.plan_kanban_move(path, &doc, 0, 2, &ws).unwrap();
    let external = format!("{changed}External\r\n");
    fs::write(&file, &external).unwrap();
    assert!(clear.apply(&v, &ws).is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), external);
}

#[test]
fn list_boundaries_survive_group_summaries_sort_and_fold_restore() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  bucket: 'if(status == "новое", ["А, Б"], ["А", "Б"])'
views:
  - type: table
    name: Lists
    groupBy: {property: formula.bucket, direction: ASC}
    order: [file.basename, цена]
    summaries: {цена: Sum}
"#;
    let (_dir, v) = sample(source);
    let mut t = v.base("Таблица.base", 0, || false).unwrap().table.unwrap();
    assert_eq!(t.rows[0].group, t.rows[2].group);
    assert!(!t.rows[0].same_group(&t.rows[2]));
    assert_eq!(t.group_range(1), Some(0..2));
    assert_eq!(t.group_range(2), Some(2..4));
    let mut totals = [t.summaries[&0][1].as_str(), t.summaries[&2][1].as_str()];
    totals.sort();
    assert_eq!(totals, ["Sum · 12", "Sum · 16"]);
    let snapshot = t.capture_folds(false, &[0].into()).unwrap();
    t.sort(Some(1), true);
    assert!(t.rows[0].same_group(&t.rows[1]));
    let reverse = source.replace("ASC", "DESC");
    let other = v.base_source(reverse, 0, || false).unwrap().table.unwrap();
    assert_eq!(other.resolve_folds(&snapshot), Some((false, [2].into(), 2)));
}

#[test]
fn automatic_list_group_order_uses_values_before_limit_and_respects_manual_order() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  lane: '[1, цена]'
views:
  - type: kanban
    groupBy: {property: formula.lane, direction: ASC}
    order: [file.basename]
    limit: 2
  - type: table
    groupBy: {property: formula.lane, direction: DESC}
    sort: [{property: formula.lane, direction: ASC}]
    order: [file.basename]
  - type: kanban
    groupBy: {property: formula.lane, direction: ASC}
    groupOrder: [[1,10], [1,8], [1,2]]
    order: [formula.lane, file.basename]
"#;
    let (dir, v) = sample(source);
    let path = "Таблица.base";
    let first = v.base(path, 0, || false).unwrap().table.unwrap();
    assert_eq!(first.rows.len(), 2);
    assert_eq!(first.rows[0].path, "B.md");
    assert_eq!(first.rows[1].path, "C.md");
    assert_eq!(
        serde_json::json!(first.group_choices.reveal_all(&[]).unwrap()),
        serde_json::json!([[1, 2], [1, 7], [1, 9], [1, 10]])
    );
    let saved = first.capture_folds(false, &[0].into()).unwrap();
    let mut second = v.base(path, 1, || false).unwrap().table.unwrap();
    second.sort(Some(0), false);
    assert_eq!(second.rows[0].path, "A.md");
    assert_eq!(second.resolve_folds(&saved), Some((false, [3].into(), 1)));
    let mut manual = v.base(path, 2, || false).unwrap().table.unwrap();
    manual.sort(Some(0), false);
    assert_eq!(manual.rows.len(), 2);
    assert_eq!(manual.rows[0].path, "A.md");
    assert_eq!(manual.rows[1].path, "B.md");
    assert_eq!(manual.empty_group_choice(1, 0), Some(1));
    assert_eq!(
        std::fs::read_to_string(dir.path().join(path)).unwrap(),
        source
    );
}

#[test]
fn empty_text_list_and_null_are_distinct_kanban_destinations() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  lane: 'if(file.basename == "A", "", if(file.basename == "B", [], null))'
views:
  - type: kanban
    groupBy: {property: formula.lane, direction: ASC}
    order: [file.basename]
  - type: kanban
    groupBy: {property: formula.lane, direction: DESC}
    order: [file.basename]
"#;
    let (_dir, v) = sample(source);
    let t = v.base("Таблица.base", 0, || false).unwrap().table.unwrap();
    let row = |name: &str| t.rows.iter().position(|r| r.cells[0] == name).unwrap();
    let (a, b, c) = (row("A"), row("B"), row("C"));
    assert_eq!(t.rows[a].group.as_deref(), Some("\"\""));
    assert_eq!(t.rows[b].group.as_deref(), Some("[]"));
    assert_eq!(t.rows[c].group.as_deref(), Some(""));
    assert!(!t.rows[a].same_group(&t.rows[c]));
    assert_eq!(t.group_range(c).unwrap().len(), 2);
    let folds = t.capture_folds(false, &[a].into()).unwrap();
    let reversed = v.base("Таблица.base", 1, || false).unwrap().table.unwrap();
    let new_a = reversed.rows.iter().position(|r| r.path == "A.md").unwrap();
    assert_eq!(
        reversed.resolve_folds(&folds),
        Some((false, [new_a].into(), 1))
    );
}

#[test]
fn group_links_by_target_even_when_labels_collide() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  bucket: 'link(if(status == "новое", "A.md", "B.md"), if(file.basename == "B", "Other", "Same"))'
views:
  - type: table
    name: Links
    groupBy: {property: formula.bucket}
    order: [file.basename, formula.bucket]
"#;
    let (_dir, v) = sample(source);
    let t = v.base("Таблица.base", 0, || false).unwrap().table.unwrap();
    let row = |name: &str| t.rows.iter().find(|r| r.cells[0] == name).unwrap();
    assert!(row("A").same_group(row("B")));
    assert_ne!(row("A").cells[1], row("B").cells[1]);
    assert_eq!(row("A").group, row("C").group);
    assert!(!row("A").same_group(row("C")));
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
fn fenced_kanban_checks_owner_before_creating_or_moving_a_note() {
    let source = r#"```base
filters: 'file.basename == "Task"'
views:
  - type: kanban
    name: Board
    groupBy: {property: note.status}
    groupOrder: [Inbox, Done]
    order: [file.basename]
```
"#;
    let dir = tempfile::tempdir().unwrap();
    let owner = "Plan.md";
    let task = "---\nstatus: Inbox\n---\nBody";
    fs::write(dir.path().join(owner), source).unwrap();
    fs::write(dir.path().join("Task.md"), task).unwrap();
    let mut v = Vault::open(dir.path()).unwrap();
    let embed = v
        .reading(owner)
        .unwrap()
        .into_iter()
        .find_map(|line| line.base)
        .unwrap();
    let (_, _, doc) = embed.load(&v, None, || false).unwrap();
    let ws = v.workspace().unwrap();
    let plan = v.plan_kanban_move(owner, &doc, 0, 1, &ws).unwrap();
    assert_eq!(plan.change_count(), 1);
    assert_eq!(plan.changes().next().unwrap().1[0]["key"], "status");
    let card = v.plan_kanban_card(owner, &doc, 1, &ws).unwrap();
    assert_eq!(
        vault::properties::fields(card.text()).unwrap()[0].values[0].text,
        "Done"
    );
    fs::write(dir.path().join(owner), format!("Changed\n{source}")).unwrap();
    assert!(plan.apply(&v, &ws).is_err());
    assert!(v.create_kanban_card(&card).is_err());
    assert!(!dir.path().join(card.path()).exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("Task.md")).unwrap(),
        task
    );
}

#[test]
fn kanban_folder_reviews_attachments_and_canvas_against_displayed_row() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("Inbox")).unwrap();
    let base = "Files.base";
    let source = r#"views:
  - type: kanban
    name: Files
    groupBy: {property: file.folder}
    groupOrder: [Inbox, "/"]
    order: [file.basename]
"#;
    fs::write(root.join(base), source).unwrap();
    fs::write(root.join("Map.canvas"), r#"{"nodes":[],"edges":[]}"#).unwrap();
    fs::write(root.join("Scan.pdf"), b"synthetic attachment").unwrap();
    let v = Vault::open(root).unwrap();
    let doc = v.base(base, 0, || false).unwrap();
    let rows = &doc.table.as_ref().unwrap().rows;
    for path in ["Map.canvas", "Scan.pdf"] {
        let row = rows.iter().position(|r| r.path == path).unwrap();
        let request = v.kanban_move_request(base, &doc, row, path, 0).unwrap();
        let dest = format!("Inbox/{path}");
        assert_eq!(request.destination(), dest);
        let rev = request.revision(&v).unwrap();
        assert_eq!(rev, v.entry_revision(path).unwrap());
        assert!(v.plan_entry_rename(path, &dest, &rev).is_ok());
        assert!(root.join(path).exists());
        assert!(!root.join(&dest).exists());
        assert!(v.kanban_move_request(base, &doc, row, path, 1).is_err());
        fs::write(root.join(&dest), "occupied").unwrap();
        assert!(v.kanban_move_request(base, &doc, row, path, 0).is_err());
        fs::remove_file(root.join(&dest)).unwrap();
    }
    let doc = v.base(base, 0, || false).unwrap();
    let row = doc
        .table
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .position(|r| r.path == "Scan.pdf")
        .unwrap();
    let request = v
        .kanban_move_request(base, &doc, row, "Scan.pdf", 0)
        .unwrap();
    fs::write(root.join("Scan.pdf"), "changed").unwrap();
    assert!(request.revision(&v).is_err());
}

#[test]
fn kanban_creation_preserves_types_and_rechecks_destination_and_definition() {
    let source = r#"filters: 'file.ext == "md"'
views:
  - type: kanban
    name: Board
    groupBy: {property: note.status}
    groupOrder: ["007", 7, false, null]
    order: [file.basename]
  - type: kanban
    name: Folders
    groupBy: {property: file.folder}
    groupOrder: [Inbox, "/", "../outside"]
    order: [file.basename]
"#;
    let (dir, _) = sample(source);
    fs::create_dir(dir.path().join("Inbox")).unwrap();
    let mut v = Vault::open(dir.path()).unwrap();
    let ws = vault::Workspace {
        properties: true,
        new_note_folder: "/".into(),
        ..Default::default()
    };
    let path = "Таблица.base";
    let doc = v.base(path, 0, || false).unwrap();
    for (index, kind) in [
        vault::properties::Format::Text,
        vault::properties::Format::Number,
        vault::properties::Format::Boolean,
    ]
    .into_iter()
    .enumerate()
    {
        let plan = v.plan_kanban_card(path, &doc, index, &ws).unwrap();
        assert_eq!(
            vault::properties::fields(plan.text()).unwrap()[0].format(),
            Some(kind)
        );
        assert!(!dir.path().join(plan.path()).exists());
    }
    let blank = v.plan_kanban_card(path, &doc, 3, &ws).unwrap();
    assert!(blank.text().is_empty());
    assert_eq!(blank.path(), "Без названия.md");
    let english = v
        .plan_kanban_card_localized(path, &doc, 3, &ws, vault::UiLanguage::En)
        .unwrap();
    assert_eq!(english.path(), "Untitled.md");
    assert_eq!(english.text(), blank.text());
    assert!(!dir.path().join(english.path()).exists());
    assert!(v.plan_kanban_card(path, &doc, 4, &ws).is_err());
    let folders = v.base(path, 1, || false).unwrap();
    assert!(v.plan_kanban_card(path, &folders, 2, &ws).is_err());
    let reserved = dir.path().join("Inbox/Untitled.md");
    fs::write(&reserved, "Existing").unwrap();
    let next = v
        .plan_kanban_card_localized(path, &folders, 0, &ws, vault::UiLanguage::En)
        .unwrap();
    assert_eq!(next.path(), "Inbox/Untitled 1.md");
    assert_eq!(fs::read_to_string(&reserved).unwrap(), "Existing");
    let first = &folders.table.as_ref().unwrap().rows[0].path;
    let (to, rev) = v.kanban_move_target(path, &folders, 0, first, 0).unwrap();
    assert_eq!(to, format!("Inbox/{first}"));
    assert_eq!(rev, v.read(first).unwrap().rev);
    assert!(v.kanban_move_target(path, &folders, 0, first, 1).is_err());
    assert!(v.kanban_move_target(path, &folders, 0, first, 2).is_err());
    fs::write(dir.path().join(&to), "occupied").unwrap();
    assert!(v.kanban_move_target(path, &folders, 0, first, 0).is_err());
    let inbox = v.plan_kanban_card(path, &folders, 0, &ws).unwrap();
    assert!(inbox.path().starts_with("Inbox/"));
    v.create_kanban_card(&inbox).unwrap();
    assert!(v.create_kanban_card(&inbox).is_err());
    fs::write(dir.path().join(path), format!("{source}\n# changed")).unwrap();
    assert!(v.create_kanban_card(&blank).is_err());
    assert!(!dir.path().join(blank.path()).exists());
}

#[test]
fn kanban_respects_group_order_and_empty_columns_without_editing_notes() {
    let source = r#"filters: 'file.ext == "md"'
views:
  - type: kanban
    name: Board
    groupBy: {property: note.status, direction: ASC}
    groupOrder: [готово, Future, новое]
    cardSize: 280
    order: [file.basename, note.цена]
  - type: table
    name: All
    order: [file.basename]
"#;
    let (dir, v) = sample(source);
    let path = "Таблица.base";
    let doc = v.base(path, 0, || false).unwrap();
    assert!(doc.supported_view_kind(0));
    let table = doc.table.as_ref().unwrap();
    assert!(table.kanban);
    assert_eq!(table.rows.len(), 3);
    assert_eq!(table.rows[0].cells[0], "C");
    assert_eq!(table.empty_groups_before(1).collect::<Vec<_>>(), ["Future"]);
    assert_eq!(table.group_range(2), Some(1..3));
    assert_eq!(table.kanban_key(), Some("status"));
    assert_eq!(table.row_group_choice(0), Some(0));
    assert_eq!(table.row_group_choice(2), Some(2));
    assert!(doc.kanban_request(path, 0, 0).is_err());
    let future = table.empty_group_choice(1, 0).unwrap();
    let (request, target) = doc.kanban_request(path, 0, future).unwrap();
    assert_eq!(target, serde_json::json!("Future"));
    let draft = v.read_base_cell(request).unwrap();
    assert_eq!(draft.key, "status");
    let (span, token) = draft
        .patch(vault::properties::Action::Value(0), "Future")
        .unwrap();
    let mut preview = draft.note.text.clone();
    preview.replace_range(span, &token);
    assert_eq!(preview, draft.note.text.replace("готово", "Future"));
    assert_eq!(
        fs::read_to_string(dir.path().join("C.md")).unwrap(),
        draft.note.text
    );
    assert!(!v.base(path, 1, || false).unwrap().table.unwrap().kanban);
    let plan = v.plan_base_add_view(path, &doc, "Other", "kanban").unwrap();
    assert_eq!(fs::read_to_string(dir.path().join(path)).unwrap(), source);
    v.apply_base_rename(&plan, true).unwrap();
    let next = v.base(path, 2, || false).unwrap();
    assert_eq!(next.view_kind(2), Some("kanban"));
    assert!(next.table.unwrap().kanban);
}

#[test]
fn move_manual_groups_preserves_intervening_ranks_and_checks_revision() {
    use vault::bases::Grouping;
    let source = r#"filters: 'file.ext == "md"'
views:
  - type: table
    name: Gaps
    groupBy: {property: status}
    groupOrder: [новое, Future, готово, ожидание]
    order: [file.basename]
"#;
    let (dir, v) = sample(source);
    let path = "Таблица.base";
    let doc = v.base(path, 0, || false).unwrap();
    let mut group = doc.grouping().unwrap();
    let values = group.order.as_mut().unwrap();
    let before = values.clone();
    assert!(!Grouping::move_value(values, 0, 4));
    assert!(!Grouping::move_value(values, 1, 1));
    assert_eq!(*values, before);
    assert!(Grouping::move_value(values, 0, 3));
    assert_eq!(
        serde_json::json!(values),
        serde_json::json!(["Future", "готово", "ожидание", "новое"])
    );
    assert!(Grouping::move_value(values, 3, 0));
    assert_eq!(*values, before);
    assert!(Grouping::move_value(values, 1, 3));
    let plan = v.plan_base_grouping(path, &doc, &group).unwrap();
    let file = dir.path().join(path);
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    let changed = format!("{source}# changed externally\n");
    fs::write(&file, &changed).unwrap();
    assert!(v.apply_base_rename(&plan, true).is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), changed);
}

#[test]
fn kanban_reorder_freezes_complete_automatic_order_with_limit() {
    let source = r#"filters: 'file.ext == "md"'
views:
  - type: kanban
    name: Cost
    groupBy: {property: цена, direction: DESC}
    order: [file.basename]
    limit: 2
"#;
    let (dir, v) = sample(source);
    let path = "Таблица.base";
    let doc = v.base(path, 0, || false).unwrap();
    let mut group = doc.grouping().unwrap();
    let choices = doc.group_choices().unwrap();
    let mut partial = choices.clone();
    partial.incomplete = true;
    assert!(group.move_rank(Some(&partial), 0, 1).is_err());
    assert!(group.move_rank(Some(choices), 0, 0).is_err());
    assert!(group.order.is_none());
    group.move_rank(Some(choices), 0, 1).unwrap();
    assert_eq!(
        serde_json::json!(group.order),
        serde_json::json!([9, 10, 7, 2])
    );
    let plan = v.plan_base_grouping(path, &doc, &group).unwrap();
    assert_eq!(fs::read_to_string(dir.path().join(path)).unwrap(), source);
    v.apply_base_rename(&plan, true).unwrap();
    let next = v.base(path, 0, || false).unwrap();
    assert!(next.grouping().unwrap() == group);
    let table = next.table.unwrap();
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.rows[0].path, "D.md");
    assert_eq!(table.rows[1].path, "A.md");
}

#[test]
fn automatic_choices_follow_group_sort_before_row_limit() {
    let source = r#"filters: 'file.ext == "md"'
views:
  - type: table
    name: Cost
    groupBy: {property: цена, direction: DESC}
    order: [file.basename]
    limit: 1
"#;
    let (_dir, v) = sample(source);
    let doc = v.base("Таблица.base", 0, || false).unwrap();
    let choices = doc.group_choices().unwrap();
    let order = choices.reveal_all(&[]).unwrap();
    assert_eq!(serde_json::json!(order), serde_json::json!([10, 9, 7, 2]));
    assert_eq!(doc.table.as_ref().unwrap().row_group_choice(0), Some(0));
    assert_eq!(choices.index(&serde_json::json!(2.0)), Some(3));
    assert_eq!(choices.index(&serde_json::json!("2")), None);
    assert_eq!(
        vault::bases::GroupChoices::invalid_entry(&[
            serde_json::json!(2),
            serde_json::json!("2"),
            serde_json::json!(2.0)
        ]),
        Some(2)
    );
}

#[test]
fn empty_group_headers_keep_positions_without_consuming_rows() {
    let source = r#"filters: 'file.ext == "md"'
views:
  - type: table
    name: Gaps
    groupBy: {property: status}
    groupOrder: [First, новое, Middle, готово, Last]
    order: [file.basename]
"#;
    let (_dir, v) = sample(source);
    let load = |limit: usize| {
        let yaml = format!("{source}    limit: {limit}\n");
        v.base_source(yaml, 0, || false).unwrap().table.unwrap()
    };
    let mut full = load(10);
    assert_eq!(full.rows.len(), 3);
    assert_eq!(full.empty_group_count(), 3);
    full.sort(Some(0), true);
    for (i, label) in [(0, "First"), (2, "Middle"), (3, "Last")] {
        assert_eq!(full.empty_groups_before(i).collect::<Vec<_>>(), [label]);
    }
    assert_eq!(full.empty_groups_before(1).len(), 0);
    assert_eq!(full.manual_group_boundary(2), 2);
    let limited = load(1);
    assert_eq!(limited.manual_group_boundary(2), 1);
    assert_eq!(
        limited.empty_groups_before(1).collect::<Vec<_>>(),
        ["Middle", "Last"]
    );
    let zero = load(0);
    assert!(zero.rows.is_empty());
    assert_eq!(
        zero.empty_groups_before(0).collect::<Vec<_>>(),
        ["First", "Middle", "Last"]
    );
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
    let hidden = load(1);
    assert!(hidden.rows.is_empty());
    let choices = &hidden.group_choices;
    assert!(!choices.incomplete);
    assert_eq!(choices.values.len(), 3);
    let status = serde_json::json!("новое");
    assert_eq!(choices.values[choices.index(&status).unwrap()].1, 2);
    let empty = serde_json::json!("будущее");
    let manual = choices
        .reveal_all(&[empty.clone(), status.clone()])
        .unwrap();
    assert_eq!(manual.len(), 4);
    assert_eq!(&manual[..2], &[empty, status]);
    let with_empty = source.replace(
        "groupOrder: []",
        "groupOrder: [будущее, новое]\n    limit: 1",
    );
    let limited = v
        .base_source(with_empty, 1, || false)
        .unwrap()
        .table
        .unwrap();
    assert_eq!(limited.rows.len(), 1);
    assert_eq!(
        limited.group_choices.values[0],
        (serde_json::json!("будущее"), 0)
    );
    assert_eq!(
        limited.group_choices.values[1],
        (serde_json::json!("новое"), 2)
    );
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
fn summary_emptiness_matches_formula_for_invisible_items() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  items: 'if(file.basename == "A", "", [""])'
  copy: 'formula.items'
  distinct: 'formula.items'
  absent: 'formula.items.isEmpty()'
views:
  - type: table
    order: [formula.items, formula.copy, formula.distinct, formula.absent]
    summaries: {formula.items: Empty, formula.copy: Filled, formula.distinct: Unique, formula.absent: Checked}
"#;
    let (_dir, vault) = sample(source);
    let table = vault
        .base("Таблица.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    assert_eq!(
        table.summaries[&0],
        ["Empty · 1", "Filled · 3", "Unique · 1", "Checked · 1"]
    );
}

#[test]
fn unique_summary_and_lists_compare_typed_values() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  spans: '[duration("2M"), duration("1M"), duration("1d"), duration("24h")].unique().sort().join("|")'
  mixed: '[true, 10, "2", false, 1, 2].sort().join("|")'
  aliases: 'link("B", file.basename)'
  targets: 'link(file.basename, "same")'
  typed: 'if(file.basename == "A", 2, "2")'
views:
  - type: table
    order: [formula.spans, formula.mixed, formula.aliases, formula.targets, formula.typed]
    summaries: {formula.aliases: Unique, formula.targets: Unique, formula.typed: Unique}
"#;
    let (_dir, vault) = sample(source);
    let table = vault
        .base("Таблица.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    assert_eq!(table.rows[0].cells[0], "1d|1M|2M");
    assert_eq!(table.rows[0].cells[1], "1|2|10|false|true|2");
    assert_eq!(table.summaries[&0][2], "Unique · 1");
    assert_eq!(
        table.summaries[&0][3],
        format!("Unique · {}", table.rows.len())
    );
    assert_eq!(table.summaries[&0][4], "Unique · 2");
}

#[test]
fn list_operations_keep_first_alias_and_distinct_fragments() {
    let source = r#"filters: 'file.basename == "A"'
formulas:
  local: '[link("B#y", "first"), link("B#x", "other"), link("B#y", "last")].unique().sort()'
  web: '[link("https://example.org/b", "B"), "https://example.org/b", link("https://example.org/a", "A")].unique().sort()'
  files: '[file("B"), file("A"), file("B")].unique().sort().map(value.basename).join(",")'
views:
  - type: table
    name: Lists
    order: [formula.local, formula.web, formula.files]
"#;
    let (_dir, vault) = sample(source);
    let table = vault
        .base("Таблица.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    let row = &table.rows[0];
    assert_eq!(row.cells, ["other, first", "A, B", "A,B"]);
    assert_eq!(row.link_cells[&0][0].fragment, "#x");
    assert_eq!(row.link_cells[&0][1].fragment, "#y");
    assert_eq!(row.link_cells[&1][1].path, "https://example.org/b");
}

#[test]
fn saved_and_interactive_sort_use_typed_list_keys_even_for_hidden_columns() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  series: '[1, [цена]]'
views:
  - type: table
    order: [file.name, formula.series]
    sort: [{property: formula.series, direction: ASC}]
  - type: table
    order: [file.name]
    sort: [{property: formula.series, direction: ASC}]
"#;
    let (_dir, vault) = sample(source);
    for index in 0..2 {
        let mut table = vault
            .base("Таблица.base", index, || false)
            .unwrap()
            .table
            .unwrap();
        let paths =
            |t: &vault::bases::Table| t.rows.iter().map(|r| r.path.clone()).collect::<Vec<_>>();
        assert_eq!(paths(&table), ["B.md", "C.md", "D.md", "A.md"]);
        if index == 0 {
            table.sort(Some(1), true);
            assert_eq!(paths(&table), ["A.md", "D.md", "C.md", "B.md"]);
            table.restore_saved_order();
            assert_eq!(paths(&table), ["B.md", "C.md", "D.md", "A.md"]);
        }
    }
}

#[test]
fn nested_lists_preserve_types_and_the_first_caption() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  numbers: '[[10], [2,3], [2], [2,1], [2]].unique().sort().map(value.join(":")).join("|")'
  links: '[[link("B#y", "first")], [link("B#x", "other")], [link("B#y", "last")]].unique().sort().flat()'
  dates: '[[duration("24h")], [duration("1d")]].unique().length'
  aliases: '[link("B#y", file.basename)]'
  has: '[[link("B#y", "first")]].contains([link("B#y", "other")]).toString()'
  diff: '([1, [2]] != [1, ["2"]]).toString()'
views:
  - type: table
    order: [formula.numbers, formula.links, formula.dates, formula.aliases, formula.has, formula.diff]
    summaries: {formula.aliases: Unique}
"#;
    let (_dir, vault) = sample(source);
    let table = vault
        .base("Таблица.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    let row = &table.rows[0];
    assert_eq!(row.cells[0], "2|2:1|2:3|10");
    assert_eq!(row.cells[1], "other, first");
    assert_eq!(row.link_cells[&1][0].fragment, "#x");
    assert_eq!(row.link_cells[&1][1].fragment, "#y");
    assert_eq!(row.cells[2], "1");
    assert_eq!(table.summaries[&0][3], "Unique · 1");
    assert_eq!(row.cells[4], "true");
    assert_eq!(row.cells[5], "true");
}

#[test]
fn random_formulas_share_one_value_per_row_until_reload() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  draw: 'random()'
  repeat: 'formula.draw'
  bad: 'random(1)'
views:
  - type: table
    name: Sample
    filters: 'formula.draw == formula.repeat'
    order: [file.name, formula.draw, formula.repeat]
    sort: [{property: formula.draw, direction: ASC}]
    limit: 3
  - type: table
    name: Stable
    order: [file.name]
  - type: table
    name: Invalid
    order: [formula.bad]
"#;
    let (dir, vault) = sample(source);
    let load = |i| vault.base("Таблица.base", i, || false).unwrap().table;
    let mut table = load(0).unwrap();
    let sample = table.random_sample.clone().unwrap();
    assert_eq!(table.rows.len(), 3);
    let mut by_path = std::collections::BTreeMap::new();
    let mut previous = 0.0;
    for row in &table.rows {
        let value = row.cell_number(1).unwrap();
        assert!((0.0..1.0).contains(&value) && value >= previous);
        assert_eq!(row.cell_number(2), Some(value));
        by_path.insert(row.path.clone(), value);
        previous = value;
    }
    table.sort(Some(0), true);
    assert_eq!(table.random_sample.as_ref(), Some(&sample));
    for row in &table.rows {
        assert_eq!(row.cell_number(1), Some(by_path[&row.path]));
    }
    assert!(load(1).unwrap().random_sample.is_none());
    assert_ne!(load(0).unwrap().random_sample.as_ref(), Some(&sample));
    assert!(load(2).is_err());
    assert_eq!(
        fs::read_to_string(dir.path().join("Таблица.base")).unwrap(),
        source
    );
}

#[test]
fn web_links_preserve_reviewable_addresses_separately_from_captions() {
    let source = r##"filters: 'file.basename == "A"'
formulas:
  page: 'link("https://EXAMPLE.org/docs?q=a,b#intro", "План")'
  list: '[link("B#Notes"), formula.page]'
  same: 'formula.page == link("https://example.org/docs?q=a,b#intro", "B")'
  url: 'formula.page.isType("url") && formula.page.startsWith("https://")'
  plain: 'formula.page.toString()'
  local: 'link(file, 42)'
  blocked: '[link("javascript:alert(1)"), link("file:///tmp/test"), link("https://user:pass@example.org/")]'
views:
  - type: table
    name: Web
    order: [formula.page, formula.list, formula.same, formula.url, formula.plain, formula.local, formula.blocked]
"##;
    let (_dir, vault) = sample(source);
    let table = vault
        .base("Таблица.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    let row = &table.rows[0];
    assert_eq!(row.cells[0], "План");
    let web = &row.link_cells[&0][0];
    assert!(web.web && web.available);
    assert_eq!(web.path, "https://example.org/docs?q=a,b#intro");
    assert_eq!(web.fragment, "");
    assert_eq!(row.link_cells[&1].len(), 2);
    assert!(!row.link_cells[&1][0].web);
    assert_eq!(row.link_cells[&1][0].fragment, "#Notes");
    assert_eq!(row.link_cells[&1][1].path, web.path);
    assert_eq!(row.cells[2], "true");
    assert_eq!(row.cells[3], "true");
    assert_eq!(row.cells[4], web.path);
    assert_eq!(row.cells[5], "42");
    assert_eq!(row.link_cells[&5][0].path, "A.md");
    assert!(!row.link_cells.contains_key(&6));
}

#[test]
fn inert_html_retains_visible_text_gauges_and_byte_ranges() {
    let source = r##"filters: 'file.basename == "A"'
formulas:
  label: 'html("<b>План <i>&amp; сроки</i></b><br><span style=\"color:#abc\">Тест</span>")'
  gauge: 'html("<progress value=" + шт + " max=8>fallback</progress>")'
  meter: 'html("<meter min=10 max=20 value=16></meter>")'
  hidden: 'html("<script>bad()</script><style>.x{}</style><img src=https://example.org/a alt=OK onerror=bad()><span hidden>secret</span>")'
  literal: 'html(escapeHTML("<b>Текст</b>"))'
  mixed: '[icon("check"), formula.gauge, formula.label]'
  typed: 'formula.label.isType("html") && html("<script>x</script>").isEmpty()'
views:
  - type: table
    name: HTML
    groupBy: {property: formula.gauge}
    order: [formula.label, formula.gauge, formula.meter, formula.hidden, formula.literal, formula.mixed, formula.typed]
"##;
    let (dir, vault) = sample(source);
    let table = vault
        .base("Таблица.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    let row = &table.rows[0];
    assert_eq!(row.cells[0], "План & сроки\nТест");
    let runs = &row.html_cells[&0];
    assert!(runs[1].style.bold && runs[1].style.italic);
    assert_eq!(runs.last().unwrap().style.color, Some(0xaabbcc));
    assert_eq!(row.group.as_deref(), Some("25%"));
    assert_eq!(row.group_html[0].progress, Some(0.25));
    assert_eq!(row.cells[2], "60%");
    assert_eq!(row.cells[3], "OK");
    assert_eq!(row.cells[4], "<b>Текст</b>");
    assert!(!row.html_cells.contains_key(&4));
    let gauge = &row.html_cells[&5][0];
    assert_eq!(&row.cells[5][gauge.start..gauge.end], "25%");
    assert_eq!(row.cells[6], "true");
    assert_eq!(
        fs::read_to_string(dir.path().join("Таблица.base")).unwrap(),
        source
    );
}

#[test]
fn lucide_cells_keep_utf8_offsets_and_group_order() {
    let source = r#"filters: 'file.basename == "A"'
formulas:
  statusIcon: 'icon("lucide-check-circle")'
  label: '["Готово", formula.statusIcon, "→", icon("arrow-right")]'
  typed: 'formula.statusIcon.isType("icon")'
  unknown: 'icon("not-a-real-icon-name")'
  empty: 'icon(null)'
views:
  - type: table
    name: Icons
    groupBy: {property: formula.statusIcon}
    groupOrder: [circle-check]
    order: [formula.label, formula.typed, formula.unknown, formula.empty]
"#;
    let (dir, vault) = sample(source);
    let table = vault
        .base("Таблица.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    assert_eq!(table.rows.len(), 1);
    let row = &table.rows[0];
    assert_eq!(row.group.as_deref(), Some("circle-check"));
    assert_eq!(row.group_icons[0].name, "circle-check");
    assert_eq!(
        row.cells,
        [
            "Готово, circle-check, →, arrow-right",
            "true",
            "not-a-real-icon-name",
            ""
        ]
    );
    assert_eq!(row.icon_cells.len(), 1);
    assert_eq!(row.icon_cells[&0].len(), 2);
    for icon in &row.icon_cells[&0] {
        assert_eq!(&row.cells[0][icon.start..icon.end], icon.name);
    }
    assert_eq!(
        fs::read_to_string(dir.path().join("Таблица.base")).unwrap(),
        source
    );
}

#[test]
fn image_formulas_keep_paths_in_tables_lists_and_card_covers() {
    use vault::bases::Cover;
    let source = r#"filters: 'file.basename == "A"'
formulas:
  art: 'image("[[poster.svg|100]]")'
  pair: '[image(file("poster.svg")), image(link("poster.svg", "Caption"))]'
  remote: 'image("https://example.org/poster.svg")'
  missing: 'image("../missing.svg")'
  typed: 'formula.art.isType("image")'
  gallery: '[image(file("poster.svg")), image("https://example.org/image.png"), image(file("poster.svg")), image("https://example.org/image.png"), image(file("poster.svg"))]'
views:
  - type: table
    name: Table
    order: [formula.art, formula.pair, formula.remote, formula.missing, formula.typed, formula.gallery]
  - type: list
    name: List
    order: [formula.art, formula.pair]
  - type: cards
    name: Cards
    image: formula.art
    order: [formula.art, formula.pair]
"#;
    let (dir, _) = sample(source);
    fs::write(dir.path().join("poster.svg"), "<svg/>").unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    for i in 0..3 {
        let table = vault
            .base("Таблица.base", i, || false)
            .unwrap()
            .table
            .unwrap();
        let row = &table.rows[0];
        assert_eq!(row.image_cells.len(), if i == 0 { 4 } else { 2 });
        assert_eq!(row.image_cells[&0], ["poster.svg"]);
        assert_eq!(row.image_cells[&1], ["poster.svg", "poster.svg"]);
        assert_eq!(row.cells[0], "poster.svg");
        if i == 0 {
            assert_eq!(row.cells[2], "https://example.org/poster.svg");
            assert_eq!(row.image_cells[&2], ["https://example.org/poster.svg"]);
            let url = "https://example.org/image.png";
            assert_eq!(
                row.image_cells[&5],
                ["poster.svg", url, "poster.svg", url, "poster.svg"]
            );
            assert_eq!(row.cells[3], "../missing.svg");
            assert_eq!(row.cells[4], "true");
        }
        if i == 2 {
            assert_eq!(row.cover, Some(Cover::Image("poster.svg".into())));
        }
    }
}

#[test]
fn list_markers_and_card_covers_distinguish_local_and_remote_images() {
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
    assert_eq!(
        cards.rows[2].cover,
        Some(Cover::Remote("https://example.org/a.png".into()))
    );
    assert_eq!(
        cards.rows[2].query_record(2)["cover"],
        serde_json::json!({"kind":"remote","url":"https://example.org/a.png"})
    );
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
        display: None,
        path: path.into(),
        view: 0,
        active: false,
        position: None,
        view_revision: None,
        view_name: first.saved_view_name().map(str::to_owned),
    };
    plan.migrate_position(&mut closed);
    assert_eq!(closed.view_name.as_deref(), Some("Порт"));
    let mut state = vault::BaseState {
        display: None,
        view_revision: None,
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
        assert!(!plan.migrate_position(&mut unrelated));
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
    assert_eq!(
        &row[start..start + first.byte_length.unwrap()],
        "one/A B.base#Порт #1"
    );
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
    let (index, mut now) = vault
        .refresh_base(path, 0, first.saved_view_name(), || false)
        .unwrap();
    assert_eq!(index, 1);
    assert_eq!(now.saved_view_name(), first.saved_view_name());
    assert!(now.restore_position(Some(pos)).is_none());
    fs::write(dir.path().join(path), format!("views:\n{a}{a}")).unwrap();
    assert!(
        vault
            .base_selected(path, 0, first.saved_view_name(), || false)
            .is_err()
    );
    assert_eq!(
        vault.base(path, 0, || false).unwrap().saved_view_name(),
        None
    );
    let legacy: vault::BaseState =
        serde_json::from_str(r#"{"path":"Таблица.base","view":0,"active":false}"#).unwrap();
    assert!(legacy.view_name.is_none());
}

#[test]
fn formatted_csv_uses_absolute_columns_and_keeps_raw_values() {
    use vault::bases::{CellFormat, CsvSeparator};

    let (_dir, vault) = sample(
        r#"filters: 'file.ext == "md"'
views:
  - type: table
    name: CSV
    order: [file.name, цена, шт]
"#,
    );
    let doc = vault.base("Таблица.base", 0, || false).unwrap();
    let table = doc.table.as_ref().unwrap();
    let row = table
        .rows
        .iter()
        .position(|row| row.cells[1] == "7")
        .unwrap();
    let formats = [
        CellFormat::Original,
        CellFormat::Decimal,
        CellFormat::Percent,
    ];
    let sep = CsvSeparator::Semicolon;
    let displayed = table
        .csv_export_formatted(Some(&[row]), Some(1..=2), sep, &formats)
        .unwrap();
    assert_eq!((displayed.rows, displayed.columns), (1, 2));
    assert!(displayed.as_str().starts_with('\u{feff}'));
    assert!(displayed.as_str().ends_with("\r\n\"7.00\";\"100.00%\""));
    let raw = table
        .csv_export_with_separator(Some(&[row]), Some(1..=2), sep)
        .unwrap();
    assert!(raw.as_str().ends_with("\r\n\"7\";\"1\""));
    assert_eq!(table.clipboard_cells(&[row], 1..=2).unwrap(), "7\t1");
    assert!(
        table
            .csv_export_formatted(None, None, sep, &formats[..2])
            .is_err()
    );

    let mut state = vault::BaseState {
        path: "Таблица.base".into(),
        view: 0,
        active: true,
        view_revision: None,
        view_name: None,
        position: None,
        display: None,
    };
    doc.capture_csv_display(&mut state, sep, true, |i| formats[i]);
    let saved = serde_json::to_string(&state).unwrap();
    let roundtrip: vault::BaseState = serde_json::from_str(&saved).unwrap();
    let (separator, formatted, columns) = doc
        .restored_csv_display(roundtrip.display.as_ref().unwrap())
        .unwrap();
    assert_eq!(separator, sep);
    assert!(formatted);
    assert_eq!(
        columns,
        &[(1, CellFormat::Decimal), (2, CellFormat::Percent)]
    );
    doc.capture_display(&mut state, sep, |i| formats[i]);
    assert!(
        !doc.restored_csv_display(state.display.as_ref().unwrap())
            .unwrap()
            .1
    );
}

#[test]
fn written_base_inputs_recheck_filtered_rows_outside_the_rolling_sample() {
    use std::{collections::BTreeSet, sync::Arc};
    use vault::bases::RowWrites;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("Rows.base"),
        r#"views:
  - type: table
    name: Open
    filters: 'status == "open"'
    order: [file.name, status]
  - type: table
    name: Names
    order: [file.name]
"#,
    )
    .unwrap();
    for n in 0..24 {
        fs::write(
            root.join(format!("Note{n:02}.md")),
            "---\r\nstatus: shut\r\n---\r\n",
        )
        .unwrap();
    }
    let vault = Vault::open(root).unwrap();
    let filtered = vault.base("Rows.base", 0, || false).unwrap();
    let names = vault.base("Rows.base", 1, || false).unwrap();
    assert!(filtered.table.unwrap().rows.is_empty());
    let mut pending = Arc::new(RowWrites::default());
    let first = pending.clone();
    let target = "Note23.md";
    let paths = BTreeSet::from([target.to_owned()]);
    Arc::make_mut(&mut pending).record(&paths);
    assert!(!first.pending());
    assert!(pending.pending());
    assert!(
        !filtered
            .rows_watch
            .changed_after_writes(&vault, &pending, || false)
    );
    let file = root.join(target);
    let time = fs::metadata(&file).unwrap().modified().unwrap();
    fs::write(&file, "---\r\nstatus: open\r\n---\r\n").unwrap();
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(time)
        .unwrap();
    assert!(
        !filtered
            .rows_watch
            .changed_after_writes(&vault, &pending, || true)
    );
    assert!(
        filtered
            .rows_watch
            .changed_after_writes(&vault, &pending, || false)
    );
    assert!(
        !names
            .rows_watch
            .changed_after_writes(&vault, &pending, || false)
    );
    let fresh = vault.base("Rows.base", 0, || false).unwrap();
    assert_eq!(fresh.table.unwrap().rows[0].path, target);
    let next = pending.clone();
    Arc::make_mut(&mut pending).record(&paths);
    assert!(!Arc::ptr_eq(&pending, &next));
    assert!(
        !fresh
            .rows_watch
            .changed_after_writes(&vault, &pending, || false)
    );
}

#[test]
fn nested_column_preserves_header_and_other_fields() {
    let (dir, vault) = sample(
        r#"filters: 'file.basename == "A"'
views:
  - type: table
    order: [note.team.name, note.team.level]
"#,
    );
    let source = "---\nteam:\n  name: 'Лёд' # keep\n  level: 2\ntags: [проект, тест]\n---\nBody";
    fs::write(dir.path().join("A.md"), source).unwrap();
    let doc = vault.base("Таблица.base", 0, || false).unwrap();
    let table = doc.table.as_ref().unwrap();
    assert_eq!(table.rows[0].cells, ["Лёд", "2"]);
    assert_eq!(table.rows[0].property_present(0), Some(true));
    let cell = vault.base_cell("Таблица.base", &doc, 0, 0).unwrap();
    assert!(cell.values_only);
    // Removing one leaf is safe while a sibling remains. Keep its comment.
    let (span, replacement) = cell.removal(None).unwrap();
    let mut removed = cell.note.text.clone();
    removed.replace_range(span, &replacement);
    assert_eq!(removed, source.replace("name: 'Лёд' ", ""));
    let (range, value) = cell
        .patch(vault::properties::Action::Value(0), "Снег")
        .unwrap();
    let mut copy = cell.note.text.clone();
    copy.replace_range(range, &value);
    assert_eq!(copy, source.replace("Лёд", "Снег"));
    let workspace = vault::Workspace::default();
    let plan = vault
        .plan_base_range("Таблица.base", &doc, &[0], 0..=1, "Снег	3", &workspace)
        .unwrap();
    assert_eq!(plan.change_count(), 2);
    assert!(
        vault
            .plan_base_range_mode(
                "Таблица.base",
                &doc,
                &[0],
                0..=1,
                "",
                &workspace,
                vault::bases::RangeMode::DeleteProperties
            )
            .is_err()
    );
    assert_eq!(fs::read_to_string(dir.path().join("A.md")).unwrap(), source);
}

#[test]
fn nested_properties_preserve_plain_dates_and_quoted_text() {
    let (dir, vault) = sample(
        r#"filters: 'file.basename == "A"'
formulas:
  dueDay: 'note.due.day'
  startHour: 'note.plan.start.hour'
  month: 'note.plan.dates[0].month'
  text: 'note.plan.dates[1].isType("string") && note.caption.isType("string")'
  linked: 'file("B.md").properties.due.year'
  readable: '!note.plan.toString().contains("$date") && note.plan.toString().contains("2024-02-20")'
  interval: '(2 * duration("1h 30m")).toString()'
  later: '(note.due + "1M -1d").format("YYYY-MM-DD")'
views:
  - type: table
    order: [formula.dueDay, formula.startHour, formula.month, formula.text, formula.linked, formula.interval, formula.later, formula.readable]
"#,
    );
    let source = "\u{feff}---\r\nимя: Дата\r\ndue: 2024-01-31\r\ncaption: '2024-01-31'\r\nplan:\r\n  start: 2024-01-31T14:30\r\n  dates: [2024-02-20, \"2024-02-20\"]\r\n---\r\n";
    for name in ["A.md", "B.md"] {
        fs::write(dir.path().join(name), source).unwrap();
    }
    let table = vault
        .base("Таблица.base", 0, || false)
        .unwrap()
        .table
        .unwrap();
    assert_eq!(
        table.rows[0].cells,
        ["31", "14", "2", "true", "2024", "3h", "2024-02-28", "true"]
    );
    for name in ["A.md", "B.md"] {
        assert_eq!(fs::read_to_string(dir.path().join(name)).unwrap(), source);
    }
}

#[test]
fn nested_objects_use_typed_fields_across_formulas_sort_and_grouping() {
    let source = r#"filters: 'file.ext == "md"'
formulas:
  ranked: 'note.entries.unique().sort().map(value.priority[0]).join("|")'
  same: '(note.entries[1] == note.entries[2]).toString()'
  contains: '[note.entries[1]].contains(note.entries[2]).toString()'
views:
  - type: table
    order: [file.name, stats, formula.ranked, formula.same, formula.contains]
    sort: [{property: stats, direction: ASC}, {property: file.name, direction: ASC}]
    summaries: {stats: Unique}
  - type: table
    order: [file.name]
    sort: [{property: stats, direction: ASC}, {property: file.name, direction: ASC}]
  - type: table
    order: [file.name]
    groupBy: {property: stats, direction: ASC}
    sort: [{property: file.name, direction: ASC}]
"#;
    let (dir, vault) = sample(source);
    for (name, stats) in [
        ("A", "{priority: [10], title: Test}"),
        ("B", "{priority: [2], title: Test}"),
        ("C", "{title: Test, priority: [2.0]}"),
        ("D", "{priority: ['2'], title: Test}"),
    ] {
        let text = format!(
            "---\nstats: {stats}\nentries:\n  - priority: [10]\n    title: Test\n  - priority: [2]\n    title: Test\n  - title: Test\n    priority: [2.0]\n---\n"
        );
        fs::write(dir.path().join(format!("{name}.md")), text).unwrap();
    }
    let paths = |t: &vault::bases::Table| t.rows.iter().map(|r| r.path.clone()).collect::<Vec<_>>();
    for view in 0..3 {
        let mut table = vault
            .base("Таблица.base", view, || false)
            .unwrap()
            .table
            .unwrap();
        assert_eq!(paths(&table), ["B.md", "C.md", "A.md", "D.md"]);
        if view == 0 {
            assert_eq!(table.rows[0].cells[2..], ["2|10", "true", "true"]);
            assert_eq!(table.summaries[&0][1], "Unique · 3");
            table.sort(Some(1), true);
            assert_eq!(paths(&table), ["D.md", "A.md", "B.md", "C.md"]);
        }
        if view == 2 {
            assert_eq!(table.group_range(0), Some(0..2));
            assert_eq!(table.group_range(2), Some(2..3));
            assert_eq!(table.group_range(3), Some(3..4));
        }
    }
    let path = "Таблица.base";
    let doc = vault.base(path, 2, || false).unwrap();
    let mut grouping = doc.grouping().unwrap();
    grouping.move_rank(doc.group_choices(), 2, 0).unwrap();
    let plan = vault.plan_base_grouping(path, &doc, &grouping).unwrap();
    vault.apply_base_rename(&plan, true).unwrap();
    let reopened = vault.base(path, 2, || false).unwrap().table.unwrap();
    assert_eq!(paths(&reopened), ["D.md", "B.md", "C.md", "A.md"]);
    assert_eq!(reopened.group_range(1), Some(1..3));
}

#[test]
fn object_dates_and_quoted_dates_with_matching_captions_remain_distinct() {
    let (dir, vault) = sample(
        r#"filters: 'file.ext == "md"'
views:
  - type: table
    order: [file.name, plan]
    groupBy: {property: plan, direction: ASC}
  - type: table
    order: [plan]
    summaries: {plan: Unique}
  - type: table
    order: [file.name]
    groupBy: {property: plan, direction: DESC}
"#,
    );
    for (name, date) in [
        ("A", "2024-01-31"),
        ("B", "'2024-01-31'"),
        ("C", "2024-01-31"),
        ("D", "\"2024-01-31\""),
    ] {
        fs::write(
            dir.path().join(format!("{name}.md")),
            format!("---\nplan: {{due: {date}}}\n---\n"),
        )
        .unwrap();
    }
    let load = |i| {
        vault
            .base("Таблица.base", i, || false)
            .unwrap()
            .table
            .unwrap()
    };
    let table = load(0);
    assert_eq!(table.rows[0].group, table.rows[2].group);
    assert_eq!(table.group_range(0), Some(0..2));
    assert_eq!(table.group_range(2), Some(2..4));
    let snapshot = table.capture_folds(false, &[0].into()).unwrap();
    assert_eq!(
        load(2).resolve_folds(&snapshot),
        Some((false, [2].into(), 2))
    );
    assert_eq!(load(1).summaries[&0][0], "Unique · 2");
}

#[test]
fn p3_empty_column_order_preserves_review_and_other_views() {
    let path = "Таблица.base";
    let source = "\u{feff}views:\r\n  - type: table\r\n    name: А\r\n    order: [] # поля\r\n    custom: '007'\r\n  - type: list\r\n    name: Б\r\n    order: []\r\n";
    // A view with unknown settings is not editable. Keep the opaque
    // field in the sibling and verify the review still preserves it.
    let (_blocked_dir, blocked) = sample(source);
    let doc = blocked.base(path, 0, || false).unwrap();
    assert!(
        blocked
            .plan_base_columns(path, &doc, &["file.name".into()])
            .is_err()
    );
    let source = source.replace("    custom: '007'\r\n", "") + "    custom: '007'\r\n";
    let (dir, v) = sample(&source);
    let doc = v.base(path, 0, || false).unwrap();
    let keys = ["file.name".to_owned(), "note.status".to_owned()];
    let plan = v.plan_base_columns(path, &doc, &keys).unwrap();
    assert!(!plan.fields().is_empty());
    let expected = source.replacen("order: []", r#"order: ["file.name","note.status"]"#, 1);
    assert_eq!(plan.preview(), expected);
    let file = dir.path().join(path);
    assert!(v.apply_base_rename(&plan, false).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    v.apply_base_rename(&plan, true).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    assert!(v.apply_base_rename(&plan, true).is_err());
}
