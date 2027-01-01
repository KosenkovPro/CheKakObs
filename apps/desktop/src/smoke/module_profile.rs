//! One shared profile round trip inside the final native editor scenario.
use super::{Desk, Window};
use crate::settings::Setting::*;
use gpui::Context;
use std::{collections::BTreeMap, fs, path::Path};

fn contents(dir: &Path) -> BTreeMap<std::ffi::OsString, Vec<u8>> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            assert!(entry.file_type().unwrap().is_file());
            (entry.file_name(), fs::read(entry.path()).unwrap())
        })
        .collect()
}

pub(super) fn round_trip(dir: &Path, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    let before = s.workspace.clone();
    let original = contents(dir);
    let mut remaining = before
        .module_switches()
        .map(|(key, _, on)| (key, on))
        .collect::<BTreeMap<_, _>>();
    assert_eq!(remaining.len(), 29);
    for setting in [
        Recovery,
        FilesView,
        VaultSearch,
        QuickSwitcher,
        Workspaces,
        GraphView,
        BackLinks,
        OutgoingLinks,
        Bookmarks,
        RandomNote,
        Outline,
        Tags,
        PagePreview,
        Properties,
        Footnotes,
        Daily,
        Templates,
        Composer,
        UniqueNote,
        Palette,
        Slash,
        Words,
        Bases,
        Canvas,
        Web,
        Slides,
        Recorder,
        Publish,
        Pair,
    ] {
        let key = setting.module_setting().unwrap();
        let initial = remaining.remove(key).expect("missing or repeated module");
        s.change_setting(setting.clone(), w, cx).unwrap();
        let changed = before
            .module_switches()
            .zip(s.workspace.module_switches())
            .filter(|(left, right)| left != right)
            .map(|(_, (name, _, on))| (name, on))
            .collect::<Vec<_>>();
        assert_eq!(changed, [(key, !initial)]);
        assert_eq!(s.v.workspace().unwrap(), s.workspace, "{key}");
        assert_eq!(contents(dir), original, "{key}");
        s.change_setting(setting, w, cx).unwrap();
        assert_eq!(s.workspace, before, "{key}");
        assert_eq!(s.v.workspace().unwrap(), before, "{key}");
        assert_eq!(contents(dir), original, "{key}");
    }
    assert!(remaining.is_empty());
}

#[cfg(not(windows))]
pub(super) fn isolated(root: &Path, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    let dir = root.join("core-modules");
    fs::create_dir(&dir).unwrap();
    let name = "Проверка.md";
    fs::write(
        dir.join(name),
        "\u{feff}---\r\nkey: '07'\r\n---\r\nТекст 🧭\r\n",
    )
    .unwrap();
    fs::write(
        dir.join("A.canvas"),
        r#"{"nodes":[],"edges":[],"custom":42}"#,
    )
    .unwrap();
    fs::write(
        dir.join("B.base"),
        "views:\n  - type: table\n    name: B\n    custom: '007'\n",
    )
    .unwrap();
    let original = contents(&dir);
    s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
    s.apply_layout(Default::default(), w, cx);
    s.edit_note(name.into(), w, cx);
    round_trip(&dir, s, w, cx);
    assert_eq!(contents(&dir), original);
    eprintln!("P3: 29 module switches, profile restored, fixture unchanged");
}
