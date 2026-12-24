use std::{path::Path, time::Instant};
use vault::{
    Exclusions, Vault,
    quick::{Index, Request},
};

#[test]
#[ignore = "uses the generated synthetic search fixtures"]
fn quick_switch_latency() {
    for size in [100, 10_000, 100_000] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/generated")
            .join(size.to_string());
        let v = Vault::open(&dir).unwrap();
        let index = Index::default();
        let q = Request {
            query: "pg00",
            recent: &[],
            excluded: &Exclusions::default(),
            canvas: true,
            bases: true,
            attachments: true,
            offset: 0,
            limit: 201,
        };
        for stage in ["names", "cold", "warm"] {
            let started = Instant::now();
            let hits = index.find(&v, &q, stage != "names", || false);
            let elapsed = started.elapsed();
            assert_eq!(hits.len(), size.min(201));
            println!(
                "switcher {size} {stage} {:.2} ms",
                elapsed.as_secs_f64() * 1000.
            );
        }
    }
}

#[test]
fn streamed_aliases_are_ranked_without_duplicates_and_cancel_cleanly() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..300 {
        std::fs::write(
            d.path().join(format!("Каталог {i:03}.md")),
            format!("---\naliases: [Карта, Список {i}]\n---\n"),
        )
        .unwrap();
    }
    let v = Vault::open(d.path()).unwrap();
    let index = Index::default();
    let mut r = Request {
        query: "крт",
        recent: &[],
        excluded: &Exclusions::default(),
        canvas: true,
        bases: true,
        attachments: true,
        offset: 0,
        limit: 201,
    };
    let mut partial = 0;
    let hits = index.stream(
        &v,
        &r,
        true,
        || false,
        |items| {
            assert!(!items.is_empty());
            partial += 1;
        },
    );
    assert!(partial > 0);
    assert_eq!(hits.len(), 201);
    assert_eq!(hits.first().unwrap().path, "Каталог 000.md");
    r.offset = 201;
    let rest = index.find(&v, &r, true, || false);
    assert_eq!(rest.len(), 99);
    assert_eq!(rest[0].path, "Каталог 201.md");
    r.query = "кт";
    r.offset = 0;
    r.limit = 500;
    let hits = index.find(&v, &r, true, || false);
    assert_eq!(hits.len(), 300);
    let cancel = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering::Relaxed;
    let result = index.stream(
        &v,
        &r,
        true,
        || cancel.load(Relaxed),
        |_| cancel.store(true, Relaxed),
    );
    assert!(result.is_empty() && cancel.load(Relaxed));
}
