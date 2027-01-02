use super::{Cmd, Desk, Entity, Ordering, PASSED, Window};
use crate::conflict::Action;
use gpui::Context;
use std::{
    env, fs,
    os::windows::process::CommandExt,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

const ROLE: &str = "CK_TEST_PARALLEL_CLIENT";
const FILES: [&str; 4] = ["Общая.md", "Переезд.md", "Удалена.md", "Возврат.md"];
const MOVED: &str = "Архив/Новое имя.md";

fn text(label: &str) -> String {
    format!("---\ntags: [проверка]\n---\n{label}\n")
}
fn raw(label: &str) -> String {
    format!("\u{feff}{}", text(label).replace('\n', "\r\n"))
}
fn local(i: usize) -> String {
    format!("Второй клиент {i}")
}

pub(super) fn check() {
    for shared in [true, false] {
        check_profiles(shared);
    }
}
fn check_profiles(shared: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join("vault");
    fs::create_dir_all(dir.join("Архив")).unwrap();
    for file in FILES {
        fs::write(dir.join(file), raw(file)).unwrap();
    }
    fs::write(root.join("fixture"), "parallel-gpui").unwrap();
    let mut children = ["first", "second"].map(|role| {
        Command::new(env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "smoke::native_editor",
                "--nocapture",
            ])
            .env(ROLE, role)
            .env(
                "LOCALAPPDATA",
                root.join(if shared { "profile" } else { role }),
            )
            .current_dir(root)
            .creation_flags(0x08000000)
            .spawn()
            .unwrap()
    });
    let start = Instant::now();
    loop {
        let results = children.each_mut().map(|p| p.try_wait().unwrap());
        if results.iter().flatten().any(|status| !status.success())
            || start.elapsed() > Duration::from_secs(60)
        {
            for child in &mut children {
                let _ = child.kill();
                let _ = child.wait();
            }
            panic!("Parallel GPUI clients failed {results:?}");
        }
        if results.iter().all(Option::is_some) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(root.join("finished").exists());
    for (name, label) in [
        (FILES[0], "Первый клиент"),
        (MOVED, FILES[1]),
        (FILES[3], "Файл вернулся"),
    ] {
        assert_eq!(fs::read(dir.join(name)).unwrap(), raw(label).as_bytes());
    }
    for i in [1, 2] {
        assert!(!dir.join(FILES[i]).exists());
    }
    let vault = vault::Vault::open(&dir).unwrap();
    let paths = vault.search("", 0);
    assert_eq!(paths.len(), 7, "{paths:?}");
    for i in 0..4 {
        let bytes = raw(&local(i));
        assert_eq!(
            paths
                .iter()
                .filter(|p| fs::read(dir.join(p)).unwrap() == bytes.as_bytes())
                .count(),
            1
        );
    }
    eprintln!(
        "Parallel GPUI clients OK · shared profile {shared} · competing save, moved, deleted, returned and four copies"
    );
}

pub(super) fn child() -> bool {
    let Ok(role) = env::var(ROLE) else {
        return false;
    };
    assert!(matches!(role.as_str(), "first" | "second"));
    let root = env::current_dir().unwrap();
    assert!(root.starts_with(env::temp_dir()));
    assert_eq!(fs::read(root.join("fixture")).unwrap(), b"parallel-gpui");
    super::run(Some(root.join("vault")));
    assert!(PASSED.load(Ordering::SeqCst));
    true
}

pub(super) fn start(desk: &Entity<Desk>, dir: &Path, w: &mut Window) -> bool {
    let Ok(role) = env::var(ROLE) else {
        return false;
    };
    let desk = desk.clone();
    let dir = dir.to_owned();
    w.on_next_frame(move |w, cx| {
        super::synthetic_input::install(cx);
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        desk.update(cx, |s, cx| {
            let first = role == "first";
            s.edit_note(FILES[0].into(), w, cx);
            if first {
                fs::write(dir.parent().unwrap().join("ready"), []).unwrap();
            } else {
                for name in &FILES[1..] {
                    s.edit_note((*name).into(), w, cx);
                }
                let ids = FILES
                    .iter()
                    .map(|name| tab(s, name).e.entity_id())
                    .collect();
                s.detach_group(ids, None, Default::default(), w, cx);
            }
            let window = w.window_handle();
            cx.spawn_in(w, async move |this, cx| {
                let mut phase = 0;
                for _ in 0..250 {
                    cx.background_executor()
                        .timer(Duration::from_millis(120))
                        .await;
                    let done = window
                        .update(cx, |_, w, cx| {
                            this.update(cx, |s, cx| {
                                let done = if first {
                                    write_first(&dir, s, w, cx)
                                } else {
                                    check_second(&dir, &mut phase, s, w, cx)
                                };
                                if done {
                                    PASSED.store(true, Ordering::SeqCst);
                                    w.remove_window();
                                }
                                done
                            })
                            .unwrap()
                        })
                        .unwrap();
                    if done {
                        return;
                    }
                }
                panic!("Parallel client {role} timeout at {phase}");
            })
            .detach();
        });
    });
    true
}
fn tab<'a>(s: &'a Desk, name: &str) -> &'a crate::Tab {
    s.tabs.iter().find(|t| t.n.path == name).unwrap()
}
fn write_first(dir: &Path, s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) -> bool {
    let root = dir.parent().unwrap();
    if !root.join("checkpointed").exists() {
        return false;
    }
    tab(s, FILES[0]).e.update(cx, |ed, cx| {
        ed.set_selected_range(0..ed.text().len(), cx);
        ed.replace(text("Первый клиент"), w, cx);
    });
    s.action(Cmd::Save, w, cx);
    assert_eq!(
        fs::read(dir.join(FILES[0])).unwrap(),
        raw("Первый клиент").as_bytes()
    );
    fs::rename(dir.join(FILES[1]), dir.join(MOVED)).unwrap();
    for i in [2, 3] {
        fs::remove_file(dir.join(FILES[i])).unwrap();
    }
    fs::write(root.join("saved"), []).unwrap();
    true
}
fn check_second(
    dir: &Path,
    phase: &mut usize,
    s: &mut Desk,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> bool {
    let root = dir.parent().unwrap();
    let reviewed = s.review.as_ref().is_some_and(|r| r.data.is_some());
    match *phase {
        0 => {
            if s.popouts.is_empty() || !root.join("ready").exists() {
                return false;
            }
            let h = s.popouts[0];
            h.update(cx, |_, other, cx| {
                assert_eq!(
                    crate::placement::monitor(other),
                    crate::placement::monitor(w)
                );
                for (i, name) in FILES.iter().enumerate() {
                    let t = tab(s, name);
                    assert_eq!(t.n.text, text(name));
                    t.e.update(cx, |ed, cx| {
                        ed.set_selected_range(0..ed.text().len(), cx);
                        ed.replace(text(&local(i)), other, cx);
                    });
                }
            })
            .unwrap();
            assert!(s.checkpoint(cx));
            fs::write(root.join("checkpointed"), []).unwrap();
            // Hold this synthetic client's autosave tick until the other process commits.
            let started = Instant::now();
            while !root.join("saved").exists() {
                assert!(started.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(!s.sync(w, cx));
        }
        1 => {
            if !s.v.contains_note(MOVED) || FILES[1..].iter().any(|name| s.v.contains_note(name)) {
                return false;
            }
            for (i, name) in FILES.iter().enumerate() {
                let t = tab(s, name);
                assert!(t.popout.is_some() && t.conflict.is_some() && t.draft.is_some());
                assert_eq!(t.e.read(cx).value().as_ref(), text(&local(i)));
            }
            show(s, 3, w, cx);
        }
        2 if reviewed => {
            // Recreate between the tree scan and confirmation in the same frame.
            let path = dir.join(FILES[3]);
            assert!(!s.v.contains_note(FILES[3]));
            fs::write(&path, raw("Файл вернулся")).unwrap();
            s.action(Cmd::KeepBoth, w, cx);
            assert!(s.recovery_in_progress());
        }
        3..=6 if s.recovery_in_progress() || s.review.as_ref().is_some_and(|r| r.saving) => {
            return false;
        }
        3..=6 if reviewed => {
            if *phase == 3 {
                assert!(s.review.as_ref().unwrap().notice.contains("изменилась"));
                assert_eq!(
                    fs::read(dir.join(FILES[3])).unwrap(),
                    raw("Файл вернулся").as_bytes()
                );
            }
            let index = 6 - *phase;
            assert_eq!(
                s.review.as_ref().unwrap().id,
                tab(s, FILES[index]).e.entity_id()
            );
            s.action(Cmd::KeepBoth, w, cx);
            assert!(s.recovery_in_progress(), "{}", s.status);
            return false;
        }
        3..=6 if s.review.is_none() => {
            let index = 6 - *phase;
            assert!(s.review.is_none(), "{}", s.status);
            assert_eq!(
                s.tabs.iter().filter(|t| t.conflict.is_some()).count(),
                index
            );
            if index > 0 {
                show(s, index - 1, w, cx);
            } else {
                s.popouts[0]
                    .update(cx, |_, other, _| {
                        other.on_next_frame(|w, cx| super::scripted_key("ctrl-shift-w", w, cx))
                    })
                    .unwrap();
            }
        }
        7 if s.popouts.is_empty() => {
            // The conflict copy is already attached, but its verified draft
            // cleanup runs on the background executor. The outer loop is bounded.
            if !s.v.drafts().unwrap().is_empty() {
                return false;
            }
            assert!(
                s.tabs
                    .iter()
                    .all(|t| t.draft.is_none() && t.conflict.is_none() && t.popout.is_none())
            );
            fs::write(root.join("finished"), []).unwrap();
            return true;
        }
        _ => return false,
    }
    *phase += 1;
    cx.notify();
    false
}
fn show(s: &mut Desk, index: usize, w: &mut Window, cx: &mut Context<Desk>) {
    let id = tab(s, FILES[index]).e.entity_id();
    s.action(Cmd::Review(Action::Show(id)), w, cx);
}
