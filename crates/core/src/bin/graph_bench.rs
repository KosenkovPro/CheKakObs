use std::{path::Path, time::Instant};
use vault::{Vault, graph::Options};
fn main() {
    println!("files,scan_ms,index_ms,global_ms,local_ms,nodes,edges");
    for n in [100, 10000, 100000] {
        let dir = Path::new("fixtures/generated").join(n.to_string());
        let start = Instant::now();
        let v = Vault::open(&dir).unwrap();
        let scan = start.elapsed().as_millis();
        let start = Instant::now();
        let index = v.link_index().unwrap();
        let index_ms = start.elapsed().as_millis();
        let start = Instant::now();
        let global = index.layout(&Options::default(), || false);
        let global_ms = start.elapsed().as_millis();
        assert_eq!(global.nodes.len(), n);
        assert_eq!(global.edges.len(), n);
        assert!(
            global
                .nodes
                .iter()
                .all(|n| n.x.is_finite() && n.y.is_finite())
        );
        let start = Instant::now();
        let local = index.layout(
            &Options {
                local: Some("Book000/Page000000.md".into()),
                depth: 2,
                ..Default::default()
            },
            || false,
        );
        let local_ms = start.elapsed().as_millis();
        assert_eq!(local.nodes.len(), 5);
        println!(
            "{n},{scan},{index_ms},{global_ms},{local_ms},{},{}",
            global.nodes.len(),
            global.edges.len()
        );
    }
}
