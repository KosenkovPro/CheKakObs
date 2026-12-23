use std::{fs, hint::black_box, time::Instant};
use vault::Vault;

fn sample(bytes: usize, stage: &str, mut op: impl FnMut()) {
    op();
    let mut times = [0; 31];
    for time in &mut times {
        let start = Instant::now();
        op();
        *time = start.elapsed().as_micros();
    }
    times.sort_unstable();
    println!(
        "hit_check,{bytes},{stage},median_us={},p95_us={}",
        times[15], times[29]
    );
}

#[test]
#[ignore = "warm-cache timing for the search result click path"]
fn search_hit_cost() {
    for size in [64 << 10, 1 << 20, 8 << 20] {
        let root = tempfile::tempdir().unwrap();
        let line = "Север 🌱 текст заметки, длинная строка для поиска.\n";
        let mut text = line.repeat(size / line.len());
        let start = text.len();
        text.push_str("Фонарь");
        let path = "Пример.md";
        fs::write(root.path().join(path), &text).unwrap();
        let vault = Vault::open(root.path()).unwrap();
        let note = vault.read(path).unwrap();
        let result = vault.find("Фонарь", 0, false, || false);
        let hit = &result.groups[0].lines[0];
        let check = |buffer: &str| {
            assert_eq!(hit.selection_in(black_box(buffer)), Some(start..text.len()));
        };
        sample(text.len(), "buffer", || check(&text));
        sample(text.len(), "open", || {
            assert!(!vault.changed(path, &note.rev));
            check(&text);
        });
        sample(text.len(), "new", || {
            let loaded = vault.read(path).unwrap();
            check(&loaded.text);
        });
        assert_eq!(fs::read_to_string(root.path().join(path)).unwrap(), text);
    }
}
