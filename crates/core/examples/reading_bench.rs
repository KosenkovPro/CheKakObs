use std::{fs, time::Instant};
use vault::Vault;

fn main() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Sample.md");
    for sections in [100, 1000, 5000] {
        let source = (0..sections)
            .map(|i| {
                format!("## **План {i}** 🧭\n- [ ] _дело_ #тег\n`[[код]]` и [[Sample|заметка]]\n\n")
            })
            .collect::<String>();
        fs::write(&path, &source).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let mut times = vec![];
        for _ in 0..6 {
            let start = Instant::now();
            let page = v.reading("Sample.md").unwrap();
            times.push(start.elapsed().as_micros());
            assert_eq!(page.len(), (sections * 4).min(5001));
            assert_eq!(page[0].text, "План 0 🧭");
            assert_eq!(page[2].spans.len(), 1);
        }
        let first = times.remove(0);
        times.sort();
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
        println!(
            "{sections} sections, {} bytes, first {first} us, warm median {} us",
            source.len(),
            times[2]
        );
    }
}
