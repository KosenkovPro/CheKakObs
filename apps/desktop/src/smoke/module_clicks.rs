use super::{Cmd, Desk, Window, live_click, scripted_key};
use gpui::{Bounds, Context, Focusable, Pixels, Point, ScrollHandle, point, px, size};
use std::{cell::RefCell, collections::HashMap, fs, path::Path};

const MODULES: [(&str, &str); 29] = [
    ("Случайная заметка", "/journal/random"),
    ("Уникальная заметка", "/journal/unique"),
    ("Ежедневные заметки", "/journal/daily"),
    ("Шаблоны", "/journal/templates"),
    ("Свойства", "/properties"),
    ("Теги", "/tags"),
    ("Палитра команд", "/palette"),
    ("Диктофон", "/recorder"),
    ("Публикация", "/publish"),
    ("Синхронизация", "/pairing"),
    ("Веб-просмотр", "/web"),
    ("Слайды", "/slides"),
    ("Компоновщик заметок", "/composer"),
    ("Слэш-команды", "/slash"),
    ("Предпросмотр страницы", "/page_preview"),
    ("Сноски", "/footnotes"),
    ("Структура", "/outline"),
    ("Восстановление файлов", "/recovery_enabled"),
    ("Файловый менеджер", "/files_enabled"),
    ("Поиск", "/search_enabled"),
    ("Исходящие ссылки", "/outgoing"),
    ("Обратные ссылки", "/backlinks"),
    ("Быстрый переход", "/quick_switcher"),
    ("Рабочие пространства", "/workspaces"),
    ("Граф", "/graph"),
    ("Закладки", "/bookmarks_enabled"),
    ("Базы (Bases)", "/bases"),
    ("Холст (Canvas)", "/canvas"),
    ("Счётчик слов", "/words"),
];
#[derive(Default)]
struct Layout {
    nav: Option<Point<Pixels>>,
    rows: HashMap<&'static str, (Bounds<Pixels>, bool)>,
    scroll: ScrollHandle,
    focus: HashMap<&'static str, gpui::FocusHandle>,
}
thread_local! {static LAYOUT:RefCell<Layout>=RefCell::default();}
pub(crate) fn nav(pt: Point<Pixels>) {
    LAYOUT.with_borrow_mut(|l| l.nav = Some(pt));
}
pub(crate) fn observe_scroll(handle: ScrollHandle) {
    LAYOUT.with_borrow_mut(|l| l.scroll = handle);
}
fn scroll() -> ScrollHandle {
    LAYOUT.with_borrow(|l| l.scroll.clone())
}
pub(crate) fn row(
    title: &'static str,
    b: Bounds<Pixels>,
    checked: bool,
    w: &Window,
    focus: gpui::FocusHandle,
) {
    assert!(
        b.size.width >= px(28.) && b.size.height >= px(16.) && b.right() <= w.viewport_size().width,
        "{title} {b:?}"
    );
    LAYOUT.with_borrow_mut(|l| {
        l.focus.insert(title, focus);
        l.rows.insert(title, (b, checked));
    });
}

const NAME: &str = "Тест.md";
const BODY: &str = "\u{feff}---\r\nkey: '07'\r\n---\r\nТекст 🧭\r\n";
const STAGE: &str = "CK_TEST_SWITCHES";

pub(super) fn child() -> bool {
    if std::env::var_os(STAGE).is_none() {
        return false;
    }
    let dir = std::env::current_dir().unwrap();
    assert!(dir.starts_with(std::env::temp_dir()) && dir.ends_with("switches"));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    assert_eq!(fs::read(dir.join(NAME)).unwrap(), BODY.as_bytes());
    super::run(Some(dir));
    assert!(super::PASSED.load(super::Ordering::SeqCst));
    println!("Switch profile verified");
    true
}

pub(super) fn verify_startup(desk: &gpui::Entity<Desk>, w: &mut Window) -> bool {
    let Ok(flag) = std::env::var(STAGE) else {
        return false;
    };
    let mixed = flag == "mixed";
    let enabled = mixed || flag.parse::<bool>().unwrap();
    let desk = desk.clone();
    w.on_next_frame(move |w, cx| {
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        let s = desk.read(cx);
        assert_eq!(s.tabs[s.active].n.path, NAME);
        let profile = serde_json::to_value(&s.workspace).unwrap();
        for (title, key) in MODULES {
            assert_eq!(
                profile.pointer(key).and_then(|v| v.as_bool()),
                Some(enabled && !(mixed && MIXED.contains(&key))),
                "Startup {title}"
            );
        }
        for cmd in [
            Cmd::Search,
            Cmd::Quick,
            Cmd::Graph(false),
            Cmd::History,
            Cmd::Layouts,
            Cmd::FilesPane,
            Cmd::Bookmarks,
            Cmd::Palette,
            Cmd::Tags,
            Cmd::Outline,
            Cmd::Outgoing,
            Cmd::Backlinks,
        ] {
            assert_eq!(
                s.enabled(&cmd),
                enabled && !(mixed && matches!(cmd, Cmd::Graph(_)))
            );
        }
        super::PASSED.store(true, super::Ordering::SeqCst);
        w.remove_window();
    });
    true
}

const MIXED: [&str; 4] = ["/journal/random", "/canvas", "/words", "/graph"];
pub(super) const TICKS: usize = 380;

fn key(key: &'static str, w: &mut Window, cx: &mut gpui::App) {
    scripted_key(key, w, cx);
    super::synthetic_input::SCRIPTED.set(true);
    w.dispatch_event(
        gpui::PlatformInput::KeyUp(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
        }),
        cx,
    );
    super::synthetic_input::SCRIPTED.set(false);
}
fn keyboard(
    step: usize,
    expected: &mut serde_json::Value,
    w: &mut Window,
    cx: &mut gpui::App,
) -> bool {
    let target = match step {
        10 => Some(0),
        12..=41 => match step - 11 {
            13 | 16 => None,
            i @ 0..=12 => Some(i),
            i @ 14..=15 => Some(i - 1),
            i => Some(i - 2),
        },
        42 => Some(27),
        46 => Some(28),
        50 => Some(24),
        _ => None,
    };
    if let Some(i) = target {
        let (title, path) = MODULES[i];
        // Traverse import and command links without activating them.
        if !LAYOUT.with_borrow(|l| {
            l.focus
                .get(title)
                .is_some_and(|f| f.contains_focused(w, cx))
        }) {
            w.on_next_frame(move |w, cx| key(if step == 42 { "shift-tab" } else { "tab" }, w, cx));
            return false;
        }
        LAYOUT.with_borrow(|l| {
            let (bounds, checked) = l
                .rows
                .get(title)
                .unwrap_or_else(|| panic!("Missing {title} step {step}"));
            assert!(
                l.focus[title].contains_focused(w, cx),
                "step {step} expected {title}, focused {:?}",
                l.focus
                    .iter()
                    .find(|(_, f)| f.contains_focused(w, cx))
                    .map(|(name, _)| name)
            );
            assert!(
                bounds.top() >= px(0.) && bounds.bottom() <= w.viewport_size().height,
                "offscreen {title} at {bounds:?}"
            );
            assert!(*checked, "Expected active {title}");
        });
        if matches!(step, 10 | 42 | 46 | 50) {
            assert!(MIXED.contains(&path));
            *expected.pointer_mut(path).unwrap() = false.into();
        }
    }
    w.on_next_frame(move |w, cx| match step {
        2 | 9 | 11..=40 | 45 | 49 => key("tab", w, cx),
        3..=8 => key("down", w, cx),
        10 | 46 | 50 => key("space", w, cx),
        41 => key("shift-tab", w, cx),
        42 => key("enter", w, cx),
        43 | 47 => key("ctrl-f", w, cx),
        44 => {
            for c in ["с", "ч", "е", "т", "ч", "и", "к"] {
                key(c, w, cx)
            }
        }
        48 => {
            for c in ["г", "р", "а", "ф"] {
                key(c, w, cx)
            }
        }
        _ => unreachable!(),
    });
    true
}

#[derive(Default)]
pub(super) struct Check {
    pass: usize,
    step: usize,
    expected: serde_json::Value,
    retries: usize,
    child: Option<std::process::Child>,
    opened: Option<gpui::AnyWindowHandle>,
}
impl Check {
    pub(super) fn step(
        &mut self,
        root: &Path,
        s: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        if self.pass == 3 {
            return true;
        }
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        self.retries += 1;
        assert!(
            self.retries < 20,
            "Module click stalled at {} / {}",
            self.pass,
            self.step
        );
        let dir = root.join("switches");
        let name = NAME;
        let note = dir.join(name);
        let body = BODY;
        let compact = self.pass != 0;
        let keys = self.pass == 2;
        let profile = if keys {
            "mixed"
        } else if compact {
            "true"
        } else {
            "false"
        };
        if self.step == 0 {
            if !compact {
                fs::create_dir(&dir).unwrap();
                fs::write(&note, body).unwrap();
            }
            s.enter_vault(vault::Vault::open(&dir).unwrap(), w, cx);
            s.apply_layout(Default::default(), w, cx);
            s.edit_note(name.into(), w, cx);
            if !compact {
                s.action(Cmd::SearchPane, w, cx);
                assert!(s.q.read(cx).focus_handle(cx).is_focused(w));
                self.expected = serde_json::to_value(&s.workspace).unwrap();
            } else {
                assert_eq!(serde_json::to_value(&s.workspace).unwrap(), self.expected);
            }
            LAYOUT.with_borrow_mut(|l| *l = Layout::default());
            s.action(Cmd::Settings, w, cx);
        } else {
            // Keep the actual handle for the close check after the desk clears it.
            let Some(handle) = s.preferences_window.or(self.opened) else {
                return false;
            };
            self.opened = Some(handle);
            let screen = w.display(cx).unwrap().id();
            let end = if keys { 51 } else { 3 + MODULES.len() };
            if self.step == end + 1 {
                assert!(
                    handle.update(cx, |_, _, _| ()).is_err(),
                    "Settings did not close"
                );
                assert!(
                    s.tabs[s.active].e.read(cx).focus_handle(cx).is_focused(w),
                    "Editor lost focus"
                );
                assert_eq!(fs::read(&note).unwrap(), body.as_bytes());
                assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
                assert_eq!(
                    serde_json::to_value(vault::Vault::open(&dir).unwrap().workspace().unwrap())
                        .unwrap(),
                    self.expected
                );
                if keys {
                    eprintln!(
                        "Module keyboard: 29 visible, Tab, Shift-Tab, Space, Enter, Ctrl-F, Cyrillic, editor focus OK"
                    );
                } else {
                    eprintln!(
                        "Module switches: 29 clicks OK compact={compact}, checked={compact}, editor focus, unchanged vault"
                    );
                }
                use std::os::windows::process::CommandExt;
                self.child = Some(
                    std::process::Command::new(std::env::current_exe().unwrap())
                        .args([
                            "--ignored",
                            "--exact",
                            "smoke::native_editor",
                            "--nocapture",
                        ])
                        .current_dir(&dir)
                        .env(STAGE, profile)
                        .env_remove("CK_HIT_BENCH")
                        .stdout(std::process::Stdio::piped())
                        .creation_flags(0x08000000)
                        .spawn()
                        .unwrap(),
                );
                self.step += 1;
                self.retries = 0;
                return false;
            }
            if self.step == end + 2 {
                let child = self.child.as_mut().unwrap();
                if child.try_wait().unwrap().is_none() {
                    if self.retries >= 18 {
                        let _ = child.kill();
                        let _ = child.wait();
                        panic!("Startup check timed out");
                    }
                    return false;
                }
                let output = self.child.take().unwrap().wait_with_output().unwrap();
                let log = String::from_utf8_lossy(&output.stdout);
                assert!(
                    output.status.success() && log.contains("Switch profile verified"),
                    "Startup check failed {log}"
                );
                assert_eq!(fs::read(&note).unwrap(), body.as_bytes());
                assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
                assert_eq!(
                    serde_json::to_value(s.v.workspace().unwrap()).unwrap(),
                    self.expected
                );
                eprintln!("Module restart: 29 settings and 12 commands OK enabled={profile}");
                self.opened = None;
                self.pass += 1;
                self.step = 0;
                self.retries = 0;
                return false;
            }
            let actual = serde_json::to_value(&s.workspace).unwrap();
            if keys {
                assert_eq!(
                    actual, self.expected,
                    "Keyboard settings step {}",
                    self.step
                );
                assert_eq!(s.v.workspace().unwrap(), s.workspace);
            } else if self.step > 3 {
                let (title, path) = MODULES[self.step - 4];
                assert_eq!(
                    actual.pointer(path).and_then(|v| v.as_bool()),
                    Some(compact),
                    "Click failed {title}, compact {compact}"
                );
                assert_eq!(actual, self.expected, "Unexpected changes after {title}");
                assert_eq!(s.v.workspace().unwrap(), s.workspace);
                assert_eq!(
                    LAYOUT.with_borrow(|l| l.rows[title].1),
                    compact,
                    "Visual state {title}"
                );
            }
            let advanced = handle
                .update(cx, |_, other, cx| {
                    assert_eq!(other.display(cx).unwrap().id(), screen);
                    if self.step == 1 {
                        if compact {
                            other.resize(size(px(570.), px(520.)));
                        }
                        return true;
                    }
                    let viewport = other.viewport_size();
                    if compact != (viewport.width < px(700.)) {
                        return false;
                    }
                    if self.step == end {
                        other.on_next_frame(|w, cx| scripted_key("escape", w, cx));
                        return true;
                    }
                    if keys {
                        return keyboard(self.step, &mut self.expected, other, cx);
                    }
                    let pt = if self.step == 2 {
                        let Some(pt) = LAYOUT.with_borrow(|l| l.nav) else {
                            return false;
                        };
                        pt
                    } else {
                        let (title, path) = MODULES[self.step - 3];
                        let Some((b, current)) = LAYOUT.with_borrow(|l| l.rows.get(title).copied())
                        else {
                            return false;
                        };
                        assert_ne!(current, compact, "Initial state {title}");
                        if b.top() < px(0.) || b.bottom() > viewport.height {
                            let handle = scroll();
                            handle.set_offset(point(px(0.), handle.offset().y - b.top() + px(52.)));
                            other.refresh();
                            return false;
                        }
                        *self.expected.pointer_mut(path).unwrap() = compact.into();
                        b.center()
                    };
                    assert!(pt.y > px(0.) && pt.y < viewport.height, "{pt:?}");
                    other.on_next_frame(move |w, cx| live_click(pt, false, w, cx));
                    true
                })
                .unwrap();
            if !advanced {
                return false;
            }
        }
        self.step += 1;
        self.retries = 0;
        false
    }
}
