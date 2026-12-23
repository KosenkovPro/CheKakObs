//! Run from the repository root with cargo run --release -p vault --example notes_bench.
use std::{fs, path::Path, time::Instant};
use vault::{Journal, Vault};

fn sample(mut f: impl FnMut()) -> (u128, u128) {
    let mut times = [0; 31];
    for us in &mut times {
        let start = Instant::now();
        f();
        *us = start.elapsed().as_nanos();
    }
    times.sort_unstable();
    (times[15], times[29])
}

fn main() {
    println!("files,exclude_book000,median_ns,p95_ns");
    for n in [100, 10000, 100000] {
        let dir = Path::new("fixtures/generated").join(n.to_string());
        let vault = Vault::open(&dir).unwrap();
        for filter in [false, true] {
            let j = Journal {
                excluded: if filter { "Book000" } else { "" }.into(),
                ..Default::default()
            };
            let (median, p95) = sample(|| {
                let result = vault.random_note(&j);
                if filter && n == 100 {
                    assert!(result.is_err());
                } else {
                    let name = result.unwrap();
                    assert!(vault.contains_note(&name));
                    assert!(!filter || !name.starts_with("Book000/"));
                }
            });
            println!("{n},{filter},{median},{p95}");
        }
    }
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("T.md"), "# {{title}}\r\n{{date}}").unwrap();
    let mut vault = Vault::open(d.path()).unwrap();
    let j = Journal {
        unique_template: "T.md".into(),
        ..Default::default()
    };
    let (median, p95) = sample(|| {
        vault.unique_note(&j).unwrap();
    });
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 32);
    println!("unique_with_template_ns,{median},{p95}");
}
