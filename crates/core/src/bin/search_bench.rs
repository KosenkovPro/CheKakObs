//! Use only the synthetic lab datasets. Timings exclude Vault::open.
use std::{path::Path, time::Instant};
use vault::{SearchIndex, Vault};
fn main() {
    println!("files,position,pass,first_us,total_us,reads,skipped,signatures_bytes,reused");
    for n in [100, 10000, 100000] {
        let v = Vault::open(&Path::new("fixtures/generated").join(n.to_string())).unwrap();
        let seed = (0..n).fold(42u32, |seed, _| {
            seed.wrapping_mul(1664525).wrapping_add(1013904223)
        });
        let late = format!("\"Сектор {seed}\"");
        for (position, query, page) in [("first", "маяк", 0), ("last", late.as_str(), n - 1)] {
            let index = SearchIndex::default();
            for pass in ["cold", "repeat", "different"] {
                let query = if pass == "different" {
                    "\"Полевой дневник · 99!\""
                } else {
                    query
                };
                let start = Instant::now();
                let mut first = None;
                let results = index.find(
                    &v,
                    query,
                    0,
                    false,
                    || false,
                    |_| {
                        first.get_or_insert(start.elapsed().as_micros());
                    },
                );
                let total = start.elapsed().as_micros();
                assert_eq!(results.error, None);
                if pass == "different" {
                    assert_eq!(results.files, 0)
                } else {
                    assert_eq!(results.files, 1);
                    assert_eq!(
                        results.groups[0].path,
                        format!("Book{:03}/Page{page:06}.md", page / 1000)
                    );
                    assert!(first.is_some());
                }
                let stats = index.stats();
                assert_eq!(stats.indexed, n);
                println!(
                    "{n},{position},{pass},{},{total},{},{},{},{}",
                    first.map(|t| t.to_string()).unwrap_or_default(),
                    stats.reads,
                    stats.skipped,
                    stats.signature_bytes,
                    stats.reused
                );
            }
        }
    }
}
