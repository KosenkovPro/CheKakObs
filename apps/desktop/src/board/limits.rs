use super::View;
use std::{fmt::Write, fs, time::Instant};
use vault::{CanvasMatch, Vault};

pub(crate) fn fixture() -> String {
    const LIMIT: usize = 8 * 1024 * 1024;
    let mut json = String::with_capacity(LIMIT + 1);
    json.push_str(r#"{"nodes":["#);
    let text = "a".repeat(2400);
    for i in 0..3000 {
        if i > 0 {
            json.push(',');
        }
        write!(json,r#"{{"id":"n{i}","type":"text","x":{},"y":{},"width":200,"height":120,"text":"{text}"}}"#, (i%60)*240,(i/60)*160).unwrap();
    }
    json.push_str(r#"],"edges":["#);
    for i in 0..6000 {
        if i > 0 {
            json.push(',');
        }
        let label = if i == 5999 { "Верфь" } else { "порт" };
        write!(
            json,
            r#"{{"id":"e{i}","fromNode":"n{}","toNode":"n{}","label":"{label}"}}"#,
            i % 3000,
            if i == 5999 {
                2998
            } else {
                (i + 1 + i / 3000) % 3000
            }
        )
        .unwrap();
    }
    json.push_str("]}");
    json.extend(std::iter::repeat_n(' ', LIMIT - json.len()));
    json
}
#[test]
fn canvas_hit_limits() {
    const FILE: &str = "Limits.canvas";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILE);
    let mut json = fixture();
    fs::write(&path, &json).unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let results = vault.find("Верфь", 0, false, || false);
    let hit = &results.groups[0].lines[0];
    assert_eq!(hit.canvas, Some(CanvasMatch::Edge("e5999".into())));
    let mut samples = Vec::new();
    for _ in 0..11 {
        let start = Instant::now();
        let data = vault.board_for_hit(FILE, hit).unwrap();
        let view = View::new(FILE.into(), data, &vault).unwrap();
        samples.push(start.elapsed().as_micros());
        assert_eq!((view.data.nodes.len(), view.data.edges.len()), (3000, 6000));
    }
    samples.sort_unstable();
    eprintln!("Canvas 8 MiB board_for_hit + View::new us {samples:?}");
    assert_eq!(fs::read(&path).unwrap(), json.as_bytes());
    json.push(' ');
    fs::write(&path, &json).unwrap();
    assert!(
        vault
            .board_for_hit(FILE, hit)
            .unwrap_err()
            .contains("8 МиБ")
    );
    assert_eq!(fs::read(&path).unwrap(), json.as_bytes());
}
