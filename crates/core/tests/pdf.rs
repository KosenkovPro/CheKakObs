use std::fs;
use vault::{LocalMedia, PdfTarget, Vault};
#[test]
fn selection_caption_without_an_open_note() {
    let dir = tempfile::tempdir().unwrap();
    let file = "A B.pdf";
    fs::write(dir.path().join(file), b"%PDF-1.4\ntest").unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let fragment = "#page=2&selection=1,0,1,7";
    let caption = Some("A B, стр. 2");
    let wiki = vault
        .clipboard_pdf_caption(file, fragment, false, caption)
        .unwrap();
    assert_eq!(wiki, format!("[[{file}{fragment}|A B, стр. 2]]"));
    let md = vault
        .clipboard_pdf_caption(file, fragment, true, caption)
        .unwrap();
    assert!(md.starts_with("[A B, стр. 2](A%20B.pdf#page=2"));
    assert!(
        vault
            .clipboard_pdf_caption(file, fragment, false, Some("bad|label"))
            .is_err()
    );
    assert_eq!(
        vault.clipboard_pdf_fragment(file, fragment, false).unwrap(),
        format!("[[{file}{fragment}]]")
    );
}

#[test]
fn links_and_reading() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::create_dir(p.join("Архив")).unwrap();
    fs::write(p.join("Архив/Z.png"), b"synthetic").unwrap();
    let bytes = b"%PDF-1.4\ntest";
    fs::write(p.join("Архив/A B.PDF"), bytes).unwrap();
    let note = "![[Архив/A B.PDF#page=3&height=400]]\n\n![Текст](Архив/A%20B.PDF#height=320&page=2)\n\n> [!note]\n> ![[Архив/A B.PDF]]\n\n~~~\n![[Архив/A B.PDF]]\n~~~\n\n%% ![[Архив/A B.PDF]] %%";
    fs::write(p.join("Тест.md"), note).unwrap();
    let v = Vault::open(p).unwrap();
    assert_eq!(v.local_media("Архив/A B.PDF"), Some(LocalMedia::Pdf));
    assert_eq!(
        v.tree(&Default::default(), 0),
        ["Архив/", "Архив/A B.PDF", "Архив/Z.png", "Тест.md"]
    );
    assert_eq!(v.tree(&["Архив/".into()].into(), 0), ["Архив/", "Тест.md"]);
    for markdown in [true, false] {
        let link = v
            .new_link(
                "Тест.md",
                "Архив/A B.PDF",
                "#page=2",
                None,
                vault::LinkFormat {
                    markdown,
                    ..Default::default()
                },
            )
            .unwrap();
        let page = v
            .reading_buffer(v.read("Тест.md").unwrap(), format!("!{link}"))
            .unwrap();
        assert_eq!(page.lines[0].pdf.as_ref().unwrap().page, 2);
    }
    let page = v.reading("Тест.md").unwrap();
    let rows = page
        .iter()
        .filter_map(|line| {
            line.pdf
                .as_ref()
                .map(|t| (t.page, t.height, line.source_row))
        })
        .collect::<Vec<_>>();
    assert_eq!(rows, [(3, Some(400), 0), (2, Some(320), 2), (1, None, 5)]);
    assert_eq!(
        v.pdf_target("Тест.md", "A B.PDF#page=2|alias")
            .unwrap()
            .unwrap()
            .page,
        2
    );
    assert_eq!(v.pdf_bytes("Архив/A B.PDF").unwrap(), bytes);
    assert_eq!(fs::read_to_string(p.join("Тест.md")).unwrap(), note);
    assert_eq!(fs::read(p.join("Архив/A B.PDF")).unwrap(), bytes)
}
#[test]
fn invalid_or_ambiguous() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::create_dir(p.join("A")).unwrap();
    for name in ["A/report.pdf", "report.pdf", "spoof.md"] {
        fs::write(p.join(name), b"invalid").unwrap()
    }
    let big = fs::File::create(p.join("big.pdf")).unwrap();
    big.set_len((64 << 20) + 1).unwrap();
    let v = Vault::open(p).unwrap();
    for frag in [
        "page=0",
        "page=-2",
        "page=1&page=2",
        "height=0",
        "height=99999",
        "page=999999999999",
        "height=bad",
        "foo=42",
    ] {
        assert!(PdfTarget::new("x.pdf".into()).fragment(frag).is_err())
    }
    for file in ["report.pdf", "../report.pdf", "big.pdf", "spoof.md"] {
        assert!(v.pdf_bytes(file).is_err())
    }
    assert!(v.pdf_target("spoof.md", "report.pdf").unwrap().is_err());
    assert!(
        v.pdf_target("spoof.md", "https://example.org/report.pdf")
            .is_none()
    );
    assert!(
        v.pdf_target("spoof.md", "A/report.pdf#page=6&selection=1,2,3,4")
            .unwrap()
            .is_ok()
    )
}
