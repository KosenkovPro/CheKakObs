use std::fs;
use vault::Vault;

#[test]
fn review_rechecks_returned_path_before_rescan_without_granting_write_access() {
    let tmp = tempfile::tempdir().unwrap();
    let name = "Вернулась.md";
    let p = tmp.path().join(name);
    fs::write(&p, "Первая").unwrap();
    let original = Vault::open(tmp.path()).unwrap();
    fs::remove_file(&p).unwrap();
    let v = original.rescan(&[name.into()]).unwrap().unwrap();
    assert!(!v.contains_note(name));
    assert!(v.review_revision(name).is_err());
    let raw = "\u{feff}Вернулась\r\n";
    fs::write(&p, raw).unwrap();
    let (stamp, disk) = v.review_source(name);
    let note = disk.unwrap();
    assert_eq!(note.text, "Вернулась\n");
    assert_eq!(stamp.as_ref().unwrap(), &note.rev);
    assert_eq!(stamp, v.review_revision(name));
    assert!(v.read(name).is_err());
    assert!(v.save(name, &note.rev, "Запись").is_err());
    assert_eq!(fs::read(&p).unwrap(), raw.as_bytes());
    fs::write(tmp.path().join("Другая.md"), "вне индекса").unwrap();
    assert!(v.review_revision("Другая.md").is_err());
    assert!(v.review_revision("../Другая.md").is_err());
    let mut previous = stamp;
    for bytes in [&[0xff, 0xff][..], &[0xff, 0xfe], b"a\0b", b"a\r\nb\n"] {
        fs::write(&p, bytes).unwrap();
        let (current, disk) = v.review_source(name);
        assert!(disk.is_err());
        assert!(current.is_ok());
        assert_ne!(previous, current);
        assert_eq!(current, v.review_revision(name));
        assert_eq!(fs::read(&p).unwrap(), bytes);
        previous = current;
    }
}
