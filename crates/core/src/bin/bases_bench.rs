use std::{path::Path, time::Instant};
use vault::Vault;

const SOURCE: &str = r#"filters: 'file.ext == "md"'
formulas:
  folder: file.folder.lower()
  weight: file.basename.length * 2
views:
  - type: table
    name: Page
    limit: 80
    order: [file.name, formula.folder, formula.weight]
  - type: table
    name: Grouped
    groupBy: {property: formula.folder, direction: ASC}
    order: [file.name, formula.folder, formula.weight]
"#;
fn main() {
    println!("files,scan_us,limited_80_us,grouped_us,sort_us");
    for n in [100, 10000, 100000] {
        let dir = Path::new("fixtures/generated").join(n.to_string());
        let start = Instant::now();
        let v = Vault::open(&dir).unwrap();
        let scan = start.elapsed().as_micros();
        let start = Instant::now();
        let sample = v
            .base_source(SOURCE.into(), 0, || false)
            .unwrap()
            .table
            .unwrap();
        let limited = start.elapsed().as_micros();
        assert_eq!(sample.rows.len(), 80);
        let start = Instant::now();
        let mut table = v
            .base_source(SOURCE.into(), 1, || false)
            .unwrap()
            .table
            .unwrap();
        let grouped = start.elapsed().as_micros();
        assert_eq!(table.rows.len(), n);
        assert!(
            table
                .rows
                .iter()
                .all(|r| r.cells[2] == "20" && r.group.as_ref() == Some(&r.cells[1]))
        );
        let start = Instant::now();
        table.sort(Some(0), true);
        let sort = start.elapsed().as_micros();
        assert!(table.rows.windows(2).all(|p| p[0].group < p[1].group
            || p[0].group == p[1].group && p[0].cells[0] >= p[1].cells[0]));
        println!("{n},{scan},{limited},{grouped},{sort}");
    }
}
