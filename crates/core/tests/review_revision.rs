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

#[cfg(windows)]
#[test]
fn external_update_waits_for_the_writer_before_installing_a_revision() {
    use std::io::Write;
    let tmp = tempfile::tempdir().unwrap();
    let name = "External.md";
    let path = tmp.path().join(name);
    fs::write(&path, "original").unwrap();
    let v = Vault::open(tmp.path()).unwrap();
    let original = v.read(name).unwrap();
    let mut writer = fs::File::create(&path).unwrap();
    writer.write_all(b"part").unwrap();
    assert!(v.read_if_changed(name, &original.rev).is_err());
    let (stamp, pending) = v.review_source(name);
    assert!(stamp.is_err() && pending.is_err());
    assert!(!v.review_is_current(name, None, &stamp));
    writer.write_all(b" two\r\n").unwrap();
    drop(writer);
    let next = v.read_if_changed(name, &original.rev).unwrap().unwrap();
    assert_eq!(next.text, "part two\n");
    assert_eq!(v.review_revision(name).unwrap(), next.rev);
    assert!(v.read_if_changed(name, &next.rev).unwrap().is_none());
}

#[cfg(windows)]
#[test]
fn reconnect_rejects_live_writers_and_pins_the_destination_until_adoption() {
    let tmp = tempfile::tempdir().unwrap();
    let old = "Before.md";
    let new = "After.md";
    let source = tmp.path().join(old);
    let target = tmp.path().join(new);
    let raw = "\u{feff}original\r\n";
    fs::write(&source, raw).unwrap();
    let before = Vault::open(tmp.path()).unwrap();
    let base = before.read(old).unwrap();
    fs::rename(&source, &target).unwrap();
    let v = before.rescan(&[old.into()]).unwrap().unwrap();
    let revision = v.review_revision(new).unwrap();
    let writer = fs::File::options().write(true).open(&target).unwrap();
    assert!(v.reconnect_candidates(&base, None, 1, || false).is_empty());
    assert!(!v.review_is_current(old, Some(new), &Ok(revision.clone())));
    for dirty in [false, true] {
        assert!(v.hold_reconnect(&base, new, &revision, dirty).is_err());
    }
    drop(writer);
    assert_eq!(
        v.reconnect_candidates(&base, None, 1, || false),
        vec![(new.to_owned(), revision.clone())]
    );
    for dirty in [false, true] {
        let (note, pin) = v.hold_reconnect(&base, new, &revision, dirty).unwrap();
        assert_eq!(note.path, new);
        assert_eq!(note.encoded(&note.text).unwrap(), raw);
        assert!(fs::File::options().write(true).open(&target).is_err());
        assert!(fs::rename(&target, &source).is_err());
        drop(pin);
    }
    fs::write(&source, raw).unwrap();
    assert!(v.hold_reconnect(&base, new, &revision, true).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), raw);
}

#[test]
fn raw_revision_does_not_authorize_rewriting_unsupported_markdown() {
    let tmp = tempfile::tempdir().unwrap();
    let name = "Unsupported.md";
    let path = tmp.path().join(name);
    for raw in ["\u{feff}---\r\nid: 007\n---\r\n", "a\rb", "a\0b", "a\r\r\n"] {
        fs::write(&path, raw).unwrap();
        let v = Vault::open(tmp.path()).unwrap();
        let rev = v.review_revision(name).unwrap();
        assert!(v.read(name).is_err());
        assert!(v.save(name, &rev, "replacement").is_err());
        let mut clock = vault::SnapshotClock::default();
        assert!(
            v.save_periodic(name, &rev, "replacement", &mut clock)
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), raw.as_bytes());
    }
}
