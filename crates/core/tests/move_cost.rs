use std::{fs, time::Instant};
use vault::{LinkPolicy, Vault};

#[test]
#[ignore = "Synthetic folder transfer with durable Markdown edits"]
fn move_cost() {
    let lab = tempfile::tempdir().unwrap();
    let r = lab.path();
    fs::create_dir(r.join("Media")).unwrap();
    for i in 0..250 {
        fs::write(
            r.join(format!("Media/{i}.svg")),
            format!("<svg><!--{i}--></svg>"),
        )
        .unwrap();
    }
    let body = "Текст ".repeat(512);
    for i in 0..1000 {
        let text = if i < 64 {
            format!("{body}\r\n![[Media/{i}.svg|60]]\r\n")
        } else {
            body.clone()
        };
        fs::write(r.join(format!("Note{i}.md")), text).unwrap();
    }
    let mut v = Vault::open(r).unwrap();
    for run in 1..=3 {
        let start = Instant::now();
        let rev = v.entry_revision("Media/").unwrap();
        let preview = Instant::now();
        let p = v.plan_entry_rename("Media/", "Images", &rev).unwrap();
        assert_eq!(p.count(), 64);
        let write = Instant::now();
        v.apply_rename(p, LinkPolicy::Once).unwrap();
        let done = Instant::now();
        assert_eq!(
            fs::read_to_string(r.join("Note63.md")).unwrap(),
            format!("{body}\r\n![[Images/63.svg|60]]\r\n")
        );
        let undo = Instant::now();
        v.undo_rename().unwrap();
        let end = Instant::now();
        eprintln!(
            "run {run} snapshot {:?} plan {:?} apply {:?} undo {:?}",
            preview - start,
            write - preview,
            done - write,
            end - undo
        );
        for i in 0..64 {
            assert_eq!(
                fs::read_to_string(r.join(format!("Note{i}.md"))).unwrap(),
                format!("{body}\r\n![[Media/{i}.svg|60]]\r\n")
            );
        }
        assert!(r.join("Media/249.svg").exists() && !r.join("Images").exists());
    }
}
