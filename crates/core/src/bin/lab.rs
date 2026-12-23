use std::{fs, hint::black_box, path::Path, time::Instant};
use vault::Vault;
fn write(p: &Path, s: &str) {
    use std::io::Write;
    fs::File::create_new(p)
        .unwrap()
        .write_all(s.as_bytes())
        .unwrap();
}
fn main() {
    let root = Path::new("fixtures/generated");
    let generate = std::env::args().nth(1).as_deref() == Some("generate");
    if generate {
        let docs = root.join("docs");
        fs::create_dir_all(&docs).unwrap();
        for (name, row, n) in [
            ("10K", "# Заметки\nEnglish 🧭 е\u{301}\n", 10240),
            ("1M", "- [ ] Запись number\n", 1048576),
            ("5M", "## Раздел\nLarge document\n", 5242880),
            ("line", "a", 262144),
            ("links", "[[10K]] [[1M|текст]]\n", 131072),
            (
                "table",
                "| A | B |\n|---|---|\n| 1 | 2 |\n\n- item\n![[sample.svg]]\n\n",
                65536,
            ),
            (
                "mixed",
                "# Привет · Hello 🧭\n\n- [ ] Проверить **текст**\n- [x] Read [[10K]]\n\n",
                1024,
            ),
        ] {
            let mut s = row.repeat(n / row.len());
            s.push_str(&" ".repeat(n - s.len()));
            write(&docs.join(format!("{name}.md")), &s);
        }
        write(
            &docs.join("sample.svg"),
            r#"<svg xmlns="http://www.w3.org/2000/svg"><circle r="10"/></svg>"#,
        );
    }
    for n in [100, 10000, 100000] {
        let dir = root.join(n.to_string());
        if generate {
            let mut seed = 42u32;
            for i in 0..n {
                let d = dir.join(format!("Book{:03}", i / 1000));
                if i % 1000 == 0 {
                    fs::create_dir_all(&d).unwrap()
                }
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                write(
                    &d.join(format!("Page{i:06}.md")),
                    &format!(
                        "# Полевой дневник · {i}\n\n## Наблюдения\n\nСектор {seed} · English 🧭 е\u{301}\n\n- [ ] Проверить **координаты**\n- [x] Записать маршрут\n\nСледующая запись → [[Page{:06}|Далее]]\n\n{}",
                        (i + 1) % n,
                        if i == 0 { "маяк" } else { "" }
                    ),
                )
            }
            continue;
        }
        let t = Instant::now();
        let v = Vault::open(&dir).unwrap();
        println!("index,{n},{}", t.elapsed().as_micros());
        let t = Instant::now();
        assert_eq!(v.search("маяк", 0).len(), 1);
        println!("search,{n},{}", t.elapsed().as_micros());
    }
    if !generate {
        let d = tempfile::tempdir().unwrap();
        let s = fs::read_to_string(root.join("docs/10K.md")).unwrap();
        write(&d.path().join("test.md"), &s);
        let test = Vault::open(d.path()).unwrap();
        let mut rev = test.read("test.md").unwrap().rev;
        for i in 0..100 {
            let data = format!("{s}{i}");
            let start = Instant::now();
            rev = test.save("test.md", &rev, &data).unwrap();
            println!("save,10K.md,{}", start.elapsed().as_micros());
            assert_eq!(test.read("test.md").unwrap().text, data)
        }
        let v = Vault::open(&root.join("docs")).unwrap();
        for p in v.search("", 0) {
            for _ in 0..100 {
                let t = Instant::now();
                black_box(v.read(&p).unwrap());
                println!("open,{p},{}", t.elapsed().as_micros())
            }
        }
    }
}
