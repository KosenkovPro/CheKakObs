use std::{collections::BTreeMap, fs};
use vault::VaultReader;

#[test]
fn cli_distinguishes_dotted_names_attachments_and_fragments() {
    let dir = tempfile::Builder::new()
        .prefix("ckobs-links")
        .tempdir()
        .unwrap();
    let root = dir.path();
    fs::create_dir(root.join("Notes")).unwrap();
    fs::write(
        root.join("Notes/Page.md"),
        concat!(
            "# Home\n[[#Home]] [[#Absent]] [[Plan.v2]] [[Plan.v2|plan]]\n",
            "[[Other#Section]] [[Other#Missing|label]] [[Other#^abc]]\n",
            "![[../Chart%201.pdf]] ![[Absent.png]] [site](https://example.org)\n",
            "\n"
        ),
    )
    .unwrap();
    fs::write(root.join("Notes/Other.md"), "# Section\n\ntext ^abc\n").unwrap();
    fs::write(root.join("Chart 1.pdf"), [0xff, 0x00]).unwrap();
    let mut reader = VaultReader::open(root).unwrap();
    let mut expected = BTreeMap::from([("Plan.v2".to_owned(), 2), ("Absent.png".to_owned(), 1)]);
    for fragments in [false, true] {
        let mut actual = BTreeMap::new();
        reader
            .unresolved_local(fragments, |source, key, count| {
                assert_eq!(source, "Notes/Page.md");
                actual.insert(key, count);
            })
            .unwrap();
        if fragments {
            expected.insert("Notes/Page.md#Absent".into(), 1);
            expected.insert("Other#Missing".into(), 1);
        }
        assert_eq!(actual, expected);
        assert!(reader.read("Chart 1.pdf").is_err());
    }
}
