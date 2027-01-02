use super::{Cmd, Desk, RightTab, run, sidebar};
use gpui::{App, Entity, EntityInputHandler, Focusable, Keystroke, Window};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
#[cfg(windows)]
mod base_position;
#[cfg(windows)]
mod base_rename;
#[cfg(windows)]
mod base_rows;
#[cfg(windows)]
mod base_windows;
#[cfg(windows)]
pub(crate) mod canvas_hits;
#[cfg(windows)]
mod card_edit;
#[cfg(windows)]
mod clients;
#[cfg(windows)]
mod core_modules;
#[cfg(windows)]
mod document_links;
#[cfg(windows)]
mod document_windows;
mod edit_session;
mod empty_groups;
mod expiry;
#[cfg(windows)]
mod file_tabs;
#[cfg(windows)]
mod group_hits;
#[cfg(windows)]
pub(super) mod group_preview;
mod history;
#[cfg(windows)]
pub(super) mod hit_latency;
#[cfg(windows)]
mod image_preview;
#[cfg(windows)]
mod inline_bases;
#[cfg(windows)]
pub(super) mod input_bench;
#[cfg(windows)]
mod linked_conflicts;
#[cfg(windows)]
mod live_bases;
#[cfg(windows)]
mod live_tags;
#[cfg(windows)]
pub(super) mod module_clicks;
mod module_profile;
mod outline_filter;
pub(super) mod p0_heading;
#[cfg(windows)]
mod pdf_preview;
mod property_scroll;
mod reader_scroll;
#[cfg(windows)]
mod row_drop;
mod scroll_session;
mod session;
#[cfg(windows)]
mod sidebar_pins;
#[cfg(windows)]
pub(super) mod synthetic_input;
#[cfg(windows)]
mod tear;
#[cfg(windows)]
mod tree_bench;
#[cfg(windows)]
pub(super) mod visit_menu;
#[cfg(windows)]
mod visits;
#[cfg(windows)]
mod window_conflicts;
#[cfg(windows)]
mod wrap_edit;
thread_local! {
    pub(super) static WINDOW_SEARCH:std::cell::RefCell<Option<Entity<super::InputState>>>=const{std::cell::RefCell::new(None)};
    pub(super) static WINDOW_FIRST:std::cell::RefCell<Option<String>>=const{std::cell::RefCell::new(None)};
}
struct Timing {
    id: u64,
    size: usize,
    repeat: bool,
    late: bool,
    started: std::time::Instant,
    first: Option<u128>,
}
thread_local! {static TIMING:std::cell::RefCell<Option<Timing>>=const{std::cell::RefCell::new(None)};}
pub(super) fn received(id: u64, complete: bool) {
    TIMING.with_borrow_mut(|current| {
        if let Some(t) = current
            && t.id == id
        {
            let time = t.started.elapsed().as_micros();
            if complete {
                println!(
                    "gpui_search,{},{},{},{},{}",
                    if t.late { "last" } else { "first" },
                    t.size,
                    if t.repeat { "repeat" } else { "cold" },
                    t.first.unwrap(),
                    time
                );
                *current = None;
            } else {
                t.first.get_or_insert(time);
            }
        }
    })
}
const LIVE: &str = "🌱 Проверка\n- [ ] дело\n[[ДлиннаяПапка/ДлиннаяПапка/ДлиннаяПапка/ДлиннаяПапка/ДлиннаяПапка/ДлиннаяПапка/ДлиннаяПапка/ДлиннаяПапка/ДлиннаяПапка/ДлиннаяПапка/ДлиннаяПапка/ДлиннаяПапка/ДлиннаяПапка/ДлиннаяПапка/13|раз]] [[Длинная вкладка 14|назад]]";
pub(super) fn toolbar_point(d: gpui::Stateful<gpui::Div>, id: usize) -> gpui::Stateful<gpui::Div> {
    use gpui::prelude::*;
    d.relative().child(
        gpui::canvas(
            |_, _, _| (),
            move |bounds, _, _, _| {
                TREE_POINTS.with_borrow_mut(|p| {
                    p.insert(id, bounds.center());
                });
            },
        )
        .absolute()
        .inset_0(),
    )
}
fn live_click(position: gpui::Point<gpui::Pixels>, control: bool, w: &mut Window, cx: &mut App) {
    live_button(position, control, gpui::MouseButton::Left, w, cx)
}
fn live_button(
    position: gpui::Point<gpui::Pixels>,
    control: bool,
    button: gpui::MouseButton,
    w: &mut Window,
    cx: &mut App,
) {
    click_modifiers(
        position,
        button,
        gpui::Modifiers {
            control,
            ..Default::default()
        },
        w,
        cx,
    );
}
fn click_modifiers(
    position: gpui::Point<gpui::Pixels>,
    button: gpui::MouseButton,
    modifiers: gpui::Modifiers,
    w: &mut Window,
    cx: &mut App,
) {
    counted_click(position, button, modifiers, 1, w, cx);
}
fn counted_click(
    position: gpui::Point<gpui::Pixels>,
    button: gpui::MouseButton,
    modifiers: gpui::Modifiers,
    click_count: usize,
    w: &mut Window,
    cx: &mut App,
) {
    use gpui::{MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
    w.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers,
        }),
        cx,
    );
    w.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            click_count,
            modifiers,
            first_mouse: false,
        }),
        cx,
    );
    w.on_next_frame(move |w, cx| {
        w.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button,
                position,
                click_count,
                modifiers,
            }),
            cx,
        );
    });
}
thread_local! {
    #[cfg(windows)]
    pub(super) static READING_IMAGE:std::cell::RefCell<(String,Option<gpui::Point<gpui::Pixels>>)>=const{std::cell::RefCell::new((String::new(),None))};
    pub(super) static MERGE_POINT:std::cell::Cell<(usize,Option<gpui::Point<gpui::Pixels>>)>=const{std::cell::Cell::new((0,None))};
    pub(super) static CONFLICT_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    #[cfg(windows)]
    pub(super) static PDF_FILTERS:std::cell::RefCell<[Option<gpui::Point<gpui::Pixels>>;5]>=const{std::cell::RefCell::new([None;5])};
    #[cfg(windows)]
    pub(super) static PDF_SIDEBAR:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    #[cfg(windows)]
    pub(super) static PDF_OUTLINE:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    #[cfg(windows)]
    pub(super) static PDF_SECTION:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    #[cfg(windows)]
    pub(super) static PDF_THUMB:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    #[cfg(windows)]
    pub(super) static PDF_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    pub(super) static AUDIO_TRACK:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    pub(super) static TREE_POINTS:std::cell::RefCell<std::collections::BTreeMap<usize,gpui::Point<gpui::Pixels>>>=const{std::cell::RefCell::new(std::collections::BTreeMap::new())};
    pub(super) static MARK_GRAPH:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    pub(super) static MARK_FILE:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    pub(super) static MARK_GROUP:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    pub(super) static WEB_MARK:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    pub(super) static MARK_POINT:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    pub(super) static MENU_SCROLL: gpui::ScrollHandle = gpui::ScrollHandle::new();
    pub(super) static SLIDE_MENU:std::cell::Cell<Option<gpui::Point<gpui::Pixels>>>=const{std::cell::Cell::new(None)};
    pub(super) static TABLE_LAYOUT:std::cell::RefCell<Option<gpui::TextLayout>>=const{std::cell::RefCell::new(None)};
    pub(super) static RETURN_LAYOUT:std::cell::RefCell<Option<(gpui::TextLayout,usize)>>=const{std::cell::RefCell::new(None)};
}
#[cfg(windows)]
fn web_sample() -> String {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        time::{Duration, Instant},
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        let start = Instant::now();
        let mut remaining = 64;
        while remaining > 0 && start.elapsed() < Duration::from_secs(40) {
            let Ok((mut stream, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            };
            remaining -= 1;
            // WebView2 can establish an idle connection before sending the
            // actual request on another socket. Do not stall the accept loop.
            std::thread::spawn(move || {
                let mut serve = || -> std::io::Result<()> {
                    stream.set_nonblocking(false)?;
                    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
                    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
                    let mut buf = [0; 16384];
                    let mut used = 0;
                    while used < buf.len() && !buf[..used].ends_with(b"\r\n\r\n") {
                        let n = stream.read(&mut buf[used..])?;
                        if n == 0 {
                            return Ok(());
                        }
                        used += n;
                    }
                    if !buf[..used].ends_with(b"\r\n\r\n") {
                        return Ok(());
                    }
                    let req = String::from_utf8_lossy(&buf[..used]);
                    let (status, body) = if req.starts_with("GET /jump ") {
                        ("302 Found\r\nLocation: /demo", "")
                    } else if req.starts_with("GET /demo ") {
                        (
                            "200 OK",
                            "<!doctype html><title>Демо</title><header>Шапка</header><img src='http://ads.localhost:1/banner'><main>Маяк 🌱</main><script>document.title='Скрипт';document.body.innerText='скрипт'</script>",
                        )
                    } else if req.starts_with("GET /attachment ") {
                        (
                            "200 OK\r\nContent-Disposition: attachment; filename=sample.txt",
                            "Test",
                        )
                    } else if req.starts_with("GET /second ") {
                        (
                            "200 OK",
                            "<!doctype html><title>Вторая</title><article>Вторая</article>",
                        )
                    } else {
                        ("404 Not Found", "")
                    };
                    write!(
                        stream,
                        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                };
                if let Err(e) = serve() {
                    eprintln!("Web fixture socket · {e}")
                }
            });
        }
    });
    base
}
#[cfg(windows)]
#[test]
fn web_fixture_split_request_and_preconnect() {
    use std::{
        io::{Read, Write},
        net::TcpStream,
        time::Duration,
    };
    let address = web_sample();
    let host = address.strip_prefix("http://").unwrap();
    let _idle = TcpStream::connect(host).unwrap();
    let mut conn = TcpStream::connect(host).unwrap();
    conn.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    conn.write_all(b"GET /ju").unwrap();
    std::thread::sleep(Duration::from_millis(60));
    conn.write_all(b"mp HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap();
    let mut response = String::new();
    conn.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 302 Found\r\nLocation: /demo\r\n"));
}
static PASSED: AtomicBool = AtomicBool::new(false);

// AppKit can terminate the process without returning from Application::run.
// Report the actual last assertion at window close. The parent still requires
// a successful child exit, and rechecks the fixture files after each restart.
#[cfg(not(windows))]
pub(super) fn verify_close(dir: &std::path::Path) {
    use std::io::Write;
    if p0_heading::requested(dir) {
        p0_heading::verify_close(dir);
        println!("heading verified at close");
    } else {
        assert!(
            PASSED.load(Ordering::SeqCst),
            "UI closed before completing the scenario"
        );
        if std::env::var_os("CK_TEST_BOARD_STAGE").is_some() {
            println!("board process passed");
        } else {
            println!("editor verified at close");
        }
    }
    std::io::stdout().flush().unwrap();
}
const EXAMPLE: &str = "~~~rust\n    // [[Parent]]\n~~~\nПосле";
const BASE: &str = "# Полевой дневник · 0\n\nмаяк";
const PARENT: &str = "![[Tasks]]\n\n> [!note]- Детали\n> Контроль";
const CALC: &str = r#"filters: 'file.ext == "md"'
formulas:
  папка: file.folder.upper()
  длина: file.basename.length * 2
  цикл: formula.цикл
  фон: '"[[образец.svg]]"'
views:
  - type: table
    name: Все
    summaries: {file.name: Filled}
    order: [file.name]
  - type: table
    name: Группы
    summaries: {formula.длина: Sum}
    filters: 'formula.длина == 2 && file.folder != "/"'
    groupBy: {property: formula.папка, direction: DESC}
    order: [file.name, formula.папка, formula.длина]
  - type: table
    name: Цикл
    order: [formula.цикл]
  - type: cards
    name: Плитки
    filters: 'file.folder != "/"'
    image: formula.фон
    cardSize: 160
    imageAspectRatio: 2
    imageFit: contain
    order: [file.name, file.folder]
  - type: list
    name: Список
    markers: numbers
    indentProperties: false
    separator: " · "
    groupBy: {property: file.folder, direction: ASC}
    groupOrder: [Проекты, Архив]
    order: [file.name, file.folder]
"#;
const RESTART_BOARD: &str = r#"{"nodes":[
 {"type":"group","id":"g","x":0,"y":0,"width":400,"height":240,"label":"Фон","background":"фон.png","backgroundStyle":"repeat"},
 {"type":"file","id":"f","x":120,"y":60,"width":160,"height":120,"file":"Образец.svg"},
 {"type":"group","id":"a","x":420,"y":0,"width":120,"height":100,"background":"фон.png","backgroundStyle":"ratio"},
 {"type":"group","id":"b","x":420,"y":120,"width":120,"height":120,"background":"Образец.svg","backgroundStyle":"cover"}
],"extra":{"flag":true}}"#;
const RESTART_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="70"><rect width="100" height="70" fill="#8449af"/></svg>"##;

const OUTLINE_NOTE: &str = "Структура.md";
fn outline_fixture(changed: bool) -> String {
    let mut text =
        String::from("\u{feff}# План\r\n## Первый\r\n# План\r\n## Второй\r\n### Задача\r\n");
    for i in 0..180 {
        text.push_str(&format!("# Тема {i}\r\n"));
    }
    if changed {
        text.push_str("Новая версия\r\n");
    }
    text
}
fn check_restart() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    fs::write(dir.join("A.md"), BASE).unwrap();
    fs::write(dir.join("Доска.canvas"), RESTART_BOARD).unwrap();
    fs::write(dir.join("Образец.svg"), RESTART_SVG).unwrap();
    image::RgbaImage::from_pixel(40, 40, image::Rgba([120, 135, 155, 255]))
        .save(dir.join("фон.png"))
        .unwrap();
    let png = fs::read(dir.join("фон.png")).unwrap();
    for path in ["A.pdf", "B.pdf"] {
        fs::write(dir.join(path), super::pdf::sample()).unwrap();
    }
    for stage in [
        "save",
        "restore",
        "pdf",
        "tree",
        "marks",
        "search",
        "empty-search",
        "empty-tabs",
        "outline-save",
        "outline-hidden",
        "outline-visible",
        "outline-filter-save",
        "outline-filter-load",
        "outline-stale",
        "history",
        "expiry",
    ] {
        if stage == "history" {
            let v = vault::Vault::open(dir).unwrap();
            let rev = v.read("A.md").unwrap().rev;
            let mut rev = v.save("A.md", &rev, &history::old()).unwrap();
            for i in 0..124 {
                rev = v.save("A.md", &rev, &format!("Версия {i}")).unwrap();
            }
            v.save("A.md", &rev, BASE).unwrap();
        }
        if matches!(stage, "outline-save" | "outline-stale") {
            fs::write(
                dir.join(OUTLINE_NOTE),
                outline_fixture(stage == "outline-stale"),
            )
            .unwrap();
        }
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .current_dir(dir)
            .args([
                "--ignored",
                "--exact",
                "smoke::native_editor",
                "--nocapture",
            ])
            .env("CK_TEST_BOARD_STAGE", stage);
        let profile = tempfile::tempdir().unwrap();
        if stage == "expiry" {
            command.env("LOCALAPPDATA", profile.path());
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let output = command.output().unwrap();
        let log = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .any(|line| line == "board process passed"),
            "{stage}: {}: {log}",
            output.status
        );
        println!("board process {stage} OK");
        assert_eq!(fs::read(dir.join("фон.png")).unwrap(), png);
        assert_eq!(fs::read(dir.join("A.md")).unwrap(), BASE.as_bytes());
        assert_eq!(
            fs::read(dir.join("Доска.canvas")).unwrap(),
            RESTART_BOARD.as_bytes()
        );
        assert_eq!(
            fs::read(dir.join("Образец.svg")).unwrap(),
            RESTART_SVG.as_bytes()
        );
        for path in ["A.pdf", "B.pdf"] {
            assert_eq!(fs::read(dir.join(path)).unwrap(), super::pdf::sample());
        }
        if matches!(stage, "history" | "expiry") {
            assert_eq!(
                fs::read_to_string(dir.join("A — копия 1.md")).unwrap(),
                history::old()
            );
            assert_eq!(
                fs::read(dir.join(OUTLINE_NOTE)).unwrap(),
                outline_fixture(true).as_bytes()
            );
            assert_eq!(dir.read_dir().unwrap().count(), 8);
            continue;
        }
        let outline = stage.starts_with("outline-");
        if outline {
            assert_eq!(
                fs::read(dir.join(OUTLINE_NOTE)).unwrap(),
                outline_fixture(stage == "outline-stale").as_bytes()
            );
        }
        assert_eq!(dir.read_dir().unwrap().count(), if outline { 7 } else { 6 });
    }
}

fn restart_outline(desk: Entity<Desk>, stage: String, w: &mut Window, cx: &mut App) {
    desk.update(cx, |s, cx| {
        if stage == "outline-save" {
            s.apply_layout(Default::default(), w, cx);
            s.edit_note(OUTLINE_NOTE.into(), w, cx);
            s.action(Cmd::Outline, w, cx);
            s.action(Cmd::PinPanel(RightTab::Outline), w, cx);
            s.tabs[s.active].outline.prepare_restart();
            s.edit_note("A.md".into(), w, cx);
        } else if stage == "outline-hidden" {
            assert_eq!(s.right_tab(), RightTab::Properties);
            let i = s.panel_index(RightTab::Outline).unwrap();
            assert!(s.tabs[i].outline.pending_restart());
            assert!(s.save_session(w, cx));
            assert!(s.tabs[i].outline.pending_restart());
            s.action(Cmd::Outline, w, cx);
        }
        assert_eq!(s.right_tab(), RightTab::Outline);
        assert_eq!(s.tabs[s.active].n.path, "A.md");
        assert_eq!(
            s.panel_path(RightTab::Outline).as_deref(),
            Some(OUTLINE_NOTE)
        );
        cx.notify();
    });
    w.on_next_frame(move |w, _| {
        w.on_next_frame(move |w, cx| {
            desk.update(cx, |s, cx| {
                let i = s.panel_index(RightTab::Outline).unwrap();
                let t = &mut s.tabs[i];
                let snapshot = t.outline.snapshot(&t.n);
                assert!(t.outline.scroll.max_offset().y > gpui::px(870.));
                let expected = vault::OutlineState {
                    follow_paused: false,
                    start: 0,
                    filter: None,
                    folded: vec![0, 3],
                    limit: 185,
                    scroll_y: 870,
                };
                if stage == "outline-stale" {
                    assert!(
                        s.layouts.last.as_ref().unwrap().tabs[i]
                            .outline
                            .as_ref()
                            .unwrap()
                            .filter
                            .is_some()
                    );
                    assert!(
                        s.outline_panel
                            .as_ref()
                            .unwrap()
                            .read(cx)
                            .value()
                            .is_empty()
                    );
                    assert_eq!(snapshot, None);
                    assert_eq!(t.outline.scroll.offset().y, gpui::px(0.));
                } else {
                    assert_eq!(snapshot.as_ref(), Some(&expected));
                }
                if stage == "outline-save" {
                    s.action(Cmd::Properties, w, cx);
                }
                assert!(s.save_session(w, cx), "{:?}", s.layout_error);
                let layout = s.v.layouts().unwrap().last.unwrap();
                assert_eq!(layout.tabs[i].outline, snapshot);
                assert!(layout.tabs[s.active].outline.is_none());
                if stage == "outline-visible" {
                    for invalid in [1, 185] {
                        let mut bad = layout.clone();
                        bad.tabs[i].outline.as_mut().unwrap().folded = vec![invalid];
                        s.apply_layout(bad, w, cx);
                        let t = &mut s.tabs[i];
                        assert_eq!(t.outline.snapshot(&t.n), None);
                    }
                    s.apply_layout(layout, w, cx);
                }
                PASSED.store(true, Ordering::SeqCst);
                w.remove_window();
            });
        });
    });
}

fn restart_left(s: &mut Desk, stage: &str, w: &mut Window, cx: &mut gpui::Context<Desk>) {
    let focused = |s: &Desk, w: &Window, cx: &App| s.q.read(cx).focus_handle(cx).is_focused(w);
    match stage {
        "tree" => {
            assert!(!s.left && !s.bookmarks && !s.search_open);
            assert!(s.term.is_empty() && s.q.read(cx).value().is_empty());
            assert_eq!(s.parked_query.as_deref(), Some("маяк"));
            s.action(Cmd::ToggleLeft, w, cx);
            s.action(Cmd::SearchPane, w, cx);
            assert_eq!(s.q.read(cx).value().as_ref(), "маяк");
            s.action(Cmd::Bookmarks, w, cx);
        }
        "marks" => {
            assert!(s.left && s.bookmarks && !focused(s, w, cx));
            assert_eq!(s.term, "маяк");
            s.action(Cmd::SearchPane, w, cx);
            assert!(focused(s, w, cx));
        }
        "search" => {
            assert!(s.left && !s.bookmarks && s.search_open && focused(s, w, cx));
            assert_eq!(s.q.read(cx).value().as_ref(), "маяк");
            s.action(Cmd::Clear, w, cx);
            s.action(Cmd::SearchPane, w, cx);
            s.focus_document(w, cx);
        }
        "empty-search" => {
            assert!(s.left && !s.bookmarks && s.search_open && !focused(s, w, cx));
            assert!(s.term.is_empty() && s.parked_query.is_none());
            s.show_manager(w, cx);
            s.manage(Cmd::LoadLayout("Дерево".into()), w, cx);
            assert!(s.left && !s.search_open && !s.bookmarks && s.term.is_empty());
            assert_eq!(s.parked_query.as_deref(), Some("маяк"));
            s.action(Cmd::SearchPane, w, cx);
            assert_eq!(s.q.read(cx).value().as_ref(), "маяк");
            s.action(Cmd::NewTab, w, cx);
            s.action(Cmd::NewTab, w, cx);
            s.action(Cmd::Cycle(false), w, cx);
            assert_eq!(s.empty_tabs, [true, false]);
            s.action(Cmd::Outline, w, cx);
            assert!(s.sidebar_visible() && s.sidebar_without_note());
            assert_eq!(s.right_tab(), RightTab::Outline);
            assert!(s.view_focus.is_focused(w));
        }
        "empty-tabs" => {
            assert_eq!(s.empty_tabs, [true, false]);
            assert_eq!(s.tabs.len(), 1);
            assert!(s.active_tree_path().is_none() && !s.can_mark_tab());
            assert!(s.view_focus.is_focused(w));
            assert_eq!(s.right_tab(), RightTab::Outline);
            assert!(s.sidebar_visible() && s.sidebar_without_note());
            assert!(!s.enabled(&Cmd::AddProperty));
            let widths = s.widths;
            s.action(Cmd::ToggleRight, w, cx);
            assert!(!s.sidebar_visible());
            s.action(Cmd::ToggleRight, w, cx);
            assert!(s.sidebar_visible());
            assert_eq!(s.widths, widths);
            for tab in [
                RightTab::Tags,
                RightTab::Properties,
                RightTab::Footnotes,
                RightTab::Backlinks,
                RightTab::Mentions,
                RightTab::Outgoing,
                RightTab::History,
            ] {
                let cmd = sidebar::command(tab);
                assert!(s.enabled(&cmd));
                s.action(cmd, w, cx);
                assert_eq!(s.right_tab(), tab);
                assert!(s.sidebar_visible() && s.sidebar_without_note());
                assert_eq!(s.tags.is_some(), tab == RightTab::Tags);
            }
            assert!(s.history.as_ref().unwrap().is_empty());
            s.action(Cmd::TabNumber(1), w, cx);
            assert!(!s.sidebar_without_note());
            assert_eq!(s.right_tab(), RightTab::History);
            assert!(s.history.as_ref().unwrap().is_empty());
            assert!(s.sidebar.history_request.is_some());
            assert_eq!(s.empty_tabs, [false, false]);
            assert_eq!(s.active_tree_path(), Some("A.md"));
            s.action(Cmd::TabNumber(9), w, cx);
            assert_eq!(s.empty_tabs, [false, true]);
            s.action(Cmd::Close, w, cx);
            assert_eq!(s.empty_tabs, [true]);
            s.action(Cmd::Close, w, cx);
            assert!(s.empty_tabs.is_empty());
            s.action(Cmd::Reopen, w, cx);
            assert_eq!(s.empty_tabs, [true]);
            s.action(Cmd::Close, w, cx);
            assert_eq!(s.v.read("A.md").unwrap().text, BASE);
            // Creating a note is an explicit step in an independent scratch vault.
            let scratch = tempfile::tempdir().unwrap();
            s.enter_vault(vault::Vault::open(scratch.path()).unwrap(), w, cx);
            assert!(s.empty_tabs.is_empty() && s.tabs.is_empty());
            s.action(Cmd::NewTab, w, cx);
            assert_eq!(scratch.path().read_dir().unwrap().count(), 0);
            s.action(Cmd::Outline, w, cx);
            assert_eq!(s.right_tab(), RightTab::Outline);
            assert!(s.save_session(w, cx));
            s.enter_vault(vault::Vault::open(scratch.path()).unwrap(), w, cx);
            assert!(s.sidebar_visible() && s.sidebar_without_note());
            assert_eq!(s.right_tab(), RightTab::Outline);
            assert_eq!(s.empty_tabs, [true]);
            s.action(Cmd::New, w, cx);
            assert!(!s.sidebar_without_note());
            assert_eq!(s.right_tab(), RightTab::Outline);
            eprintln!("Empty sidebar: all eight panels, resize state and note-free restart OK");
            assert!(s.empty_tabs.is_empty());
            assert_eq!(s.tabs.len(), 1);
            assert_eq!(scratch.path().read_dir().unwrap().count(), 1);
            assert!(s.v.read(&s.tabs[0].n.path).unwrap().text.is_empty());
            assert!(s.save_session(w, cx));
            return;
        }
        _ => unreachable!(),
    }
    assert!(s.save_session(w, cx), "{:?}", s.layout_error);
}
fn restart_window(desk: Entity<Desk>, dir: PathBuf, w: &mut Window, stage: String) {
    w.on_next_frame(move |w, cx| {
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        if stage == "expiry" {
            return expiry::start(desk, w);
        }
        if stage == "history" {
            return history::start(desk, w);
        }
        if stage.starts_with("outline-filter-") {
            return outline_filter::start(desk, w, stage == "outline-filter-load");
        }
        if stage.starts_with("outline-") {
            return restart_outline(desk, stage, w, cx);
        }
        desk.update(cx, |s, cx| {
            assert_eq!(s.tabs[s.active].n.path, "A.md");
            if matches!(
                stage.as_str(),
                "tree" | "marks" | "search" | "empty-search" | "empty-tabs"
            ) {
                restart_left(s, &stage, w, cx);
                PASSED.store(true, Ordering::SeqCst);
                w.remove_window();
                return;
            }
            if stage == "pdf" {
                let tabs = s.pdf.states();
                assert_eq!(tabs.len(), 2);
                assert_eq!(tabs[0].scroll, [0, 175]);
                assert_eq!(tabs[1].scroll, [85, 0]);
                assert_eq!(
                    (&*tabs[0].path, tabs[0].zoom, tabs[0].page, tabs[0].active),
                    ("A.pdf", 2, 2, true)
                );
                assert_eq!(
                    (&*tabs[1].path, tabs[1].zoom, tabs[1].page, tabs[1].active),
                    ("B.pdf", 1, 1, false)
                );
                assert!(s.board.is_none());
                s.action(Cmd::Open("Доска.canvas".into()), w, cx);
            }
            let pdf = stage == "pdf";
            let restore = stage == "restore";
            if stage == "save" {
                assert!(s.board.is_none());
                s.action(Cmd::Open("Доска.canvas".into()), w, cx);
                s.board
                    .as_mut()
                    .unwrap()
                    .magnify(1.25, gpui::point(gpui::px(80.), gpui::px(-40.)));
                cx.notify();
            }
            assert_eq!(s.board.as_ref().unwrap().path, "Доска.canvas");
            assert_eq!(s.board_states()[0].zoom, 1.25);
            assert_eq!(s.board_states()[0].pan, [-20., 10.]);
            let window = w.window_handle();
            cx.spawn_in(w, async move |this, cx| {
                let mut phase = 0;
                for _ in 0..100 {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(100))
                        .await;
                    let done = window
                        .update(cx, |_, w, cx| {
                            this.update(cx, |s, cx| {
                                let view = s.board.as_ref().unwrap();
                                let svg = s.pictures.dimensions("Образец.svg");
                                let png = s.pictures.dimensions("фон.png");
                                match phase {
                                    0 if svg == Some((100, 70)) && png == Some((40, 40)) => {
                                        assert_eq!(view.images.len(), 2);
                                        if restore {
                                            let pos = view.bounds.get().origin
                                                + view.screen(&view.data.nodes[1]).center();
                                            w.on_next_frame(move |w, cx| {
                                                live_click(pos, false, w, cx)
                                            });
                                            cx.notify();
                                            phase = 1;
                                        } else {
                                            phase = 5;
                                        }
                                    }
                                    1 if s.zoom.as_deref() == Some("Образец.svg")
                                        && svg.is_some() =>
                                    {
                                        assert!(png.is_none());
                                        w.on_next_frame(|w, cx| {
                                            w.dispatch_keystroke(
                                                Keystroke::parse("escape").unwrap(),
                                                cx,
                                            );
                                        });
                                        cx.notify();
                                        phase = 2;
                                    }
                                    2 if s.zoom.is_none() && svg.is_some() && png.is_some() => {
                                        fs::remove_file(dir.join("Образец.svg")).unwrap();
                                        phase = 3;
                                    }
                                    3 if svg.is_none()
                                        && s.pictures.board_error("Образец.svg").is_some() =>
                                    {
                                        assert_eq!(png, Some((40, 40)));
                                        fs::write(dir.join("Образец.svg"), RESTART_SVG).unwrap();
                                        phase = 4;
                                    }
                                    4 if svg == Some((100, 70)) => phase = 5,
                                    5 => {
                                        assert_eq!(s.board_states()[0].pan, [-20., 10.]);
                                        if restore {
                                            s.action(Cmd::Open("A.pdf".into()), w, cx);
                                            s.action(Cmd::Open("B.pdf".into()), w, cx);
                                            s.pdf_key("+", w, cx);
                                            s.pdf.scroll.set_offset(gpui::point(
                                                gpui::px(-85.),
                                                gpui::px(0.),
                                            ));
                                            s.open_pdf(
                                                vault::PdfTarget {
                                                    page: 2,
                                                    ..vault::PdfTarget::new("A.pdf".into())
                                                },
                                                w,
                                                cx,
                                            );
                                            s.pdf_key("+", w, cx);
                                            s.pdf_key("+", w, cx);
                                            s.pdf.scroll.set_offset(gpui::point(
                                                gpui::px(0.),
                                                gpui::px(-175.),
                                            ));
                                        }
                                        if pdf {
                                            s.action(Cmd::Open("A.md".into()), w, cx);
                                            s.action(Cmd::SearchPane, w, cx);
                                            s.q.update(cx, |q, cx| q.set_value("маяк", w, cx));
                                            s.action(Cmd::FilesPane, w, cx);
                                            assert_eq!(s.parked_query.as_deref(), Some("маяк"));
                                            s.show_manager(w, cx);
                                            s.manager
                                                .as_ref()
                                                .unwrap()
                                                .name
                                                .update(cx, |q, cx| q.set_value("Дерево", w, cx));
                                            s.manage(Cmd::SaveLayout, w, cx);
                                            assert!(s.layouts.named.contains_key("Дерево"));
                                            s.manage(Cmd::DismissLayouts, w, cx);
                                            s.action(Cmd::ToggleLeft, w, cx);
                                        }
                                        assert!(s.save_session(w, cx), "{:?}", s.layout_error);
                                        PASSED.store(true, Ordering::SeqCst);
                                        w.remove_window();
                                        return true;
                                    }
                                    _ => (),
                                }
                                false
                            })
                            .unwrap()
                        })
                        .unwrap();
                    if done {
                        return;
                    }
                }
                panic!("Canvas restart timed out at {phase}")
            })
            .detach()
        });
    })
}

#[cfg_attr(windows, test)]
#[cfg_attr(
    windows,
    ignore = "Requires a second display and a native Windows desktop"
)]
#[cfg_attr(
    not(windows),
    allow(
        dead_code,
        reason = "Unix runs this GPUI entry point from the separate native-ui main thread harness"
    )
)]
pub(super) fn native_editor() {
    assert_eq!(std::env::var("CK_SECOND").as_deref(), Ok("1"));
    #[cfg(windows)]
    if module_clicks::child() {
        return;
    }
    if let Ok(stage) = std::env::var("CK_TEST_BOARD_STAGE") {
        assert!(matches!(
            stage.as_str(),
            "save"
                | "restore"
                | "pdf"
                | "tree"
                | "marks"
                | "search"
                | "empty-search"
                | "empty-tabs"
                | "outline-save"
                | "outline-hidden"
                | "outline-visible"
                | "outline-filter-save"
                | "outline-filter-load"
                | "outline-stale"
                | "history"
                | "expiry"
        ));
        let dir = std::env::current_dir().unwrap();
        assert!(
            dir.canonicalize()
                .unwrap()
                .starts_with(std::env::temp_dir().canonicalize().unwrap())
        );
        assert_eq!(
            fs::read(dir.join("Доска.canvas")).unwrap(),
            RESTART_BOARD.as_bytes()
        );
        assert_eq!(
            fs::read(dir.join("Образец.svg")).unwrap(),
            RESTART_SVG.as_bytes()
        );
        if stage == "expiry" {
            expiry::prepare(&dir)
        }
        run(Some(dir));
        assert!(PASSED.load(Ordering::SeqCst));
        #[cfg(windows)]
        println!("board process passed");
        return;
    }
    #[cfg(windows)]
    if clients::child() {
        return;
    }
    // Windows resolves a drop against the topmost window at the screen coordinates.
    // Keep other smoke sessions off this display, including during child-process checks.
    let display_lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(std::env::temp_dir().join("CheKakObs-native-editor.lock"))
        .unwrap();
    display_lock.lock().unwrap();
    #[cfg(windows)]
    if std::env::var("CK_HIT_BENCH").as_deref() == Ok("1") {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("A.md"), BASE).unwrap();
        run(Some(dir.path().to_owned()));
        assert!(PASSED.load(Ordering::SeqCst));
        return;
    }
    #[cfg(windows)]
    if let Ok(case) = std::env::var("CK_INPUT_BENCH") {
        input_bench::run_fixture(&case);
        assert!(PASSED.load(Ordering::SeqCst));
        return;
    }
    #[cfg(windows)]
    if let Ok(size) = std::env::var("CK_TREE_BENCH") {
        tree_bench::run_fixture(size.parse().unwrap());
        assert!(PASSED.load(Ordering::SeqCst));
        return;
    }
    #[cfg(windows)]
    clients::check();
    #[cfg(windows)]
    super::pdf::verify_hover_cancel();
    check_restart();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), BASE).unwrap();
    let lost = dir.path().join("Lost.md");
    fs::write(&lost, "original").unwrap();
    vault::Vault::open(dir.path())
        .unwrap()
        .checkpoint("Lost.md", "\u{feff}текст\r\nчерновика", &mut None)
        .unwrap();
    fs::remove_file(lost).unwrap();
    fs::write(dir.path().join("Parent.md"), PARENT).unwrap();
    fs::write(dir.path().join("Tasks.md"), "- [ ] проверить маяк").unwrap();
    fs::write(
        dir.path().join("Sections.md"),
        "\u{feff}# **Раз**\r\n_Внутри_\r\n---\r\n🧭\r\n# Два\r\nконец",
    )
    .unwrap();
    fs::write(dir.path().join("Example.md"), EXAMPLE).unwrap();
    fs::create_dir(dir.path().join("Archive")).unwrap();
    fs::write(dir.path().join("Map.md"), "![[./city.svg|50]]").unwrap();
    fs::write(
        dir.path().join("city.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50"/>"#,
    )
    .unwrap();
    run(Some(dir.path().to_owned()));
    assert!(PASSED.load(Ordering::SeqCst))
}
// Count from the end of the context menu, one keyboard event per frame.
#[cfg(windows)]
fn menu_from_end(w: &mut Window, steps: usize) {
    w.on_next_frame(move |w, cx| {
        scripted_key("up", w, cx);
        if steps > 1 {
            menu_from_end(w, steps - 1);
        }
    });
}
fn scripted_key(key: &'static str, w: &mut Window, cx: &mut App) {
    #[cfg(windows)]
    synthetic_input::SCRIPTED.set(true);
    // GPUI binds these editor actions to different keys on macOS, not
    // just a different modifier. Keep the same action for each test step.
    #[cfg(target_os = "macos")]
    let key = match key {
        "ctrl-y" => "cmd-shift-z",
        "ctrl-home" => "cmd-up",
        "ctrl-end" => "cmd-down",
        other => other,
    };
    let stroke = Keystroke::parse(key).unwrap();
    #[cfg(target_os = "macos")]
    let stroke = {
        // Use the advertised Mac gesture, keeping physical Control for
        // tab cycling and shortcuts reserved by the OS.
        let mut native = stroke.clone();
        if stroke.modifiers.control {
            native.modifiers.control = false;
            native.modifiers.platform = true;
            if crate::hotkeys::chord(&native).is_none() {
                native = stroke;
            }
        }
        native
    };
    w.dispatch_keystroke(stroke, cx);
    #[cfg(windows)]
    synthetic_input::SCRIPTED.set(false);
}
fn after_copy(
    desk: Entity<Desk>,
    w: &mut Window,
    frames: usize,
    then: impl FnOnce(Entity<Desk>, &mut Window, &mut App) + 'static,
) {
    assert!(frames < 600, "Conflict copy timeout");
    w.on_next_frame(move |w, cx| {
        if desk.read(cx).recovery_in_progress() {
            after_copy(desk, w, frames + 1, then);
        } else {
            then(desk, w, cx);
        }
    });
    w.refresh();
}

fn after_recovery(
    desk: Entity<Desk>,
    w: &mut Window,
    dir: PathBuf,
    trash: bool,
    frames: usize,
    then: impl FnOnce(&mut Desk, &mut Window, &mut gpui::Context<Desk>) + 'static,
) {
    assert!(frames < 600, "Recovery panel timeout, trash={trash}");
    w.on_next_frame(move |w, cx| {
        let ready = desk.update(cx, |s, cx| {
            if trash {
                crate::recovery_panel::List::<vault::Deleted>::exercise(s, w, cx)
            } else {
                crate::recovery_panel::List::<vault::Snapshot>::exercise(s, w, cx)
            }
        });
        if !ready {
            after_recovery(desk, w, dir, trash, frames + 1, then);
        } else if trash {
            desk.update(cx, |s, cx| then(s, w, cx));
        } else {
            desk.update(cx, |s, cx| {
                assert_eq!(s.tabs[0].n.text, "текст\nчерновика");
                assert!(!dir.join("Lost.md").exists());
                assert_eq!(
                    fs::read_to_string(dir.join(&s.tabs[0].n.path)).unwrap(),
                    "\u{feff}текст\r\nчерновика"
                );
                s.action(Cmd::Close, w, cx);
                s.action(Cmd::Trash, w, cx);
            });
            after_recovery(desk, w, dir, true, 0, then);
        }
    });
    w.refresh();
}

pub(super) fn exercise(desk: Entity<Desk>, dir: PathBuf, w: &mut Window) {
    if p0_heading::requested(&dir) {
        return p0_heading::exercise(desk, dir, w);
    }
    #[cfg(windows)]
    if module_clicks::verify_startup(&desk, w) {
        return;
    }
    #[cfg(windows)]
    if clients::start(&desk, &dir, w) {
        return;
    }
    #[cfg(windows)]
    if std::env::var("CK_HIT_BENCH").as_deref() == Ok("1") {
        return hit_latency::exercise(desk, w);
    }
    #[cfg(windows)]
    if input_bench::start(&desk, w) || tree_bench::start(&desk, w) {
        return;
    }
    if let Ok(stage) = std::env::var("CK_TEST_BOARD_STAGE") {
        return restart_window(desk, dir, w, stage);
    }
    #[cfg(target_os = "macos")]
    {
        let initial = desk.clone();
        w.on_next_frame(move |w, cx| {
            initial.update(cx, |s, cx| s.focus_document(w, cx));
            exercise_editor(desk, dir, w);
            w.refresh();
        });
    }
    #[cfg(not(target_os = "macos"))]
    exercise_editor(desk, dir, w);
}

fn exercise_editor(desk: Entity<Desk>, dir: PathBuf, w: &mut Window) {
    w.on_next_frame(move |w, cx| {
        let file = dir.join("A.md");
        #[cfg(windows)]
        synthetic_input::install(cx);
        let key = scripted_key;
        let editor=desk.read(cx).tabs[0].e.clone();
        let start=BASE.find("маяк").unwrap();
        editor.update(cx,|e,cx|e.set_selections(vec![(start..BASE.len(),true),(2..2+"Полевой".len(),false)],cx));
        key("ctrl-b",w,cx);
        assert_eq!(editor.read(cx).value().as_ref(),"# **Полевой** дневник · 0\n\n**маяк**");
        assert_eq!(editor.read(cx).selections()[0],(start+6..BASE.len()+6,true));
        assert_eq!(editor.read(cx).selections().len(),2);
        key("ctrl-z",w,cx);
        assert_eq!(editor.read(cx).value().as_ref(),BASE);
        key("ctrl-y",w,cx);
        assert!(editor.read(cx).value().ends_with("**маяк**"));
        key("ctrl-z",w,cx);
        assert_eq!(editor.read(cx).value().as_ref(),BASE);
        editor.update(cx,|e,cx|e.set_selected_range(start..BASE.len(),cx));
        key("ctrl-l",w,cx);
        assert_eq!(editor.read(cx).value().as_ref(),BASE.replace("маяк","- [ ] маяк"));
        assert_eq!(editor.read(cx).selected_range(),start+6..BASE.len()+6);
        key("ctrl-l",w,cx);
        assert!(editor.read(cx).value().ends_with("- [x] маяк"));
        key("ctrl-z",w,cx);
        assert!(editor.read(cx).value().ends_with("- [ ] маяк"));
        assert_eq!(editor.read(cx).selected_range(),start+6..BASE.len()+6);
        key("ctrl-z",w,cx);
        assert_eq!(editor.read(cx).value().as_ref(),BASE);
        assert_eq!(editor.read(cx).selected_range(),start..BASE.len());
        editor.update(cx,|e,cx|e.set_selections(vec![(2..BASE.len(),true)],cx));
        key("ctrl-l",w,cx);
        key("ctrl-z",w,cx);
        assert_eq!(editor.read(cx).selections()[0],(2..BASE.len(),true));
        editor.update(cx,|e,cx|e.set_selected_range(0..BASE.len(),cx));
        desk.update(cx,|s,cx|{
            let headings = s.commands("Заголовок ");
            for level in 1..=6 {
                let id = format!("heading-{level}");
                assert_eq!(headings.iter().filter(|(_, cmd)| {
                    crate::hotkeys::Command::lookup(cmd).is_some_and(|command| command.id == id)
                }).count(), 1, "{id}");
            }
            s.action(Cmd::Lines(vault::LineStyle::Quote),w,cx);
            assert_eq!(editor.read(cx).value().as_ref(),"> # Полевой дневник · 0\n\n> маяк");
            s.action(Cmd::Lines(vault::LineStyle::Quote),w,cx);
            assert_eq!(editor.read(cx).value().as_ref(),BASE);
        });
        editor.update(cx,|e,cx|e.set_selected_range(start..BASE.len(),cx));
        key("ctrl-b",w,cx);
        key("ctrl-i",w,cx);
        assert!(editor.read(cx).value().ends_with("***маяк***"));
        key("ctrl-i",w,cx);
        assert!(editor.read(cx).value().ends_with("**маяк**"));
        key("ctrl-b",w,cx);
        assert_eq!(editor.read(cx).value().as_ref(),BASE);
        key("ctrl-g", w, cx);
        assert!(desk.read(cx).graph.is_some());
        desk.update(cx, |s, cx| s.action(Cmd::Close, w, cx));
        key("f2", w, cx);
        let input = desk.read(cx).rename.as_ref().unwrap().input.clone();
        assert_eq!(input.read(cx).value().as_ref(), "A");
        desk.update(cx, |s, cx| s.action(Cmd::Cancel, w, cx));
        let editor = desk.read(cx).tabs[0].e.clone();
        // Reproduce navigation at the original truncation boundary, not just
        // in the body. Capture only the action and revisions on failure.
        let vault = desk.read(cx).v.clone();
        let disk_before = vault.indexed_revision("A.md").unwrap();
        let at = "# Полевой днев".len();
        let end = BASE.find('\n').unwrap();
        for range in [at..at, at..end] {
            editor.update(cx, |e, cx| e.set_selected_range(range, cx));
            for press in 1..=3 {
                key("end", w, cx);
                let state = editor.read(cx);
                assert!(state.focus_handle(cx).is_focused(w), "End {press}: focus");
                let note = &desk.read(cx).tabs[0].n;
                assert_eq!(
                    vault.buffer_revision(note, &state.value()).unwrap(),
                    vault.buffer_revision(note, BASE).unwrap(),
                    "End {press}: heading"
                );
            }
        }
        assert_eq!(vault.indexed_revision("A.md").unwrap(), disk_before);
        editor.update(cx, |e, cx| {
            e.set_cursor_position(gpui_component::input::Position::new(2, 0), w, cx)
        });
        for _ in 0..145 {
            key("end", w, cx)
        }
        assert_eq!(editor.read(cx).value().as_ref(), BASE);
        editor.update(cx, |e, cx| e.insert(" Тест 🧭 е́", w, cx));
        let local = format!("{BASE} Тест 🧭 е́");
        assert_eq!(editor.read(cx).value().as_ref(), local);
        desk.update(cx, |s, cx| s.action(Cmd::Close, w, cx));
        assert!(desk.read(cx).tabs.is_empty());
        assert_eq!(fs::read_to_string(&file).unwrap(), local);
        let unsaved = desk.update(cx, |s, cx| {
            s.open("A.md".into(), w, cx);
            s.tabs[0].e.update(cx, |e, cx| e.insert("LOCAL", w, cx));
            let unsaved = s.tabs[0].e.read(cx).value();
            fs::write(&file, "EXTERNAL").unwrap();
            s.action(Cmd::Format(vault::Format::Strong),w,cx);
            assert_eq!(s.tabs[0].e.read(cx).value(),unsaved);
            assert!(!s.sync(w, cx));
            assert!(s.tabs[0].conflict.is_some());
            s.action(Cmd::KeepBoth, w, cx);
            unsaved
        });
        after_copy(desk, w, 0, move |desk, w, cx| {
        desk.update(cx, |s, cx| {
            assert_eq!(s.tabs[0].n.text, unsaved.as_ref());
            assert_ne!(s.tabs[0].n.path, "A.md");
            assert_eq!(fs::read_to_string(&file).unwrap(), "EXTERNAL");
            s.open("A.md".into(), w, cx);
            fs::write(&file, "RELOAD").unwrap();
            assert!(s.sync(w, cx));
            assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(), "RELOAD");
            s.action(Cmd::History, w, cx);
            assert!(s.sidebar.history_request.is_some());
            let original = s.v.history("A.md").unwrap()
                .into_iter()
                .find(|x| !x.draft && s.v.snapshot_text("A.md", x).unwrap() == BASE)
                .expect("pre-edit snapshot retained across external changes");
            let preview = s.v.preview_snapshot("A.md", &original).unwrap();
            let copy = std::sync::Arc::make_mut(&mut s.v).restore_preview("A.md", &preview).unwrap();
            s.refresh(cx);
            s.navigate(copy, w, cx);
            assert_eq!(s.tabs[s.active].n.text, BASE);
            assert_eq!(fs::read_to_string(&file).unwrap(), "RELOAD");
            // The previous conflict may have reserved A.md with a recovery draft.
            // Test restoration to the original path on a separate clean note.
            std::sync::Arc::make_mut(&mut s.v).create("Recycle.md", "RELOAD").unwrap();
            s.open("Recycle.md".into(), w, cx);
            let file = file.with_file_name("Recycle.md");
            s.action(Cmd::Delete, w, cx);
            assert!(s.deleting.is_some());
            s.action(Cmd::Cancel, w, cx);
            s.action(Cmd::ConfirmDelete, w, cx);
            assert!(file.exists());
            s.action(Cmd::Delete, w, cx);
            fs::write(&file, "UPDATED").unwrap();
            s.action(Cmd::ConfirmDelete, w, cx);
            assert_eq!(fs::read_to_string(&file).unwrap(), "UPDATED");
            s.action(Cmd::Delete, w, cx);
            s.action(Cmd::ConfirmDelete, w, cx);
            assert!(!file.exists());
            while !s.tabs.is_empty() {
                let count = s.tabs.len();
                s.action(Cmd::Close, w, cx);
                assert!(s.tabs.len() < count)
            }
            s.action(Cmd::Drafts, w, cx);
        });
        after_recovery(desk.clone(), w, dir.clone(), false, 0, move |s, w, cx| {
            assert_eq!(s.tabs[0].n.path, "Recycle.md");
            assert_eq!(s.tabs[0].n.text, "UPDATED");
            assert_eq!(fs::read_to_string(dir.join("Recycle.md")).unwrap(), "UPDATED");
            s.action(Cmd::Duplicate, w, cx);
            assert_eq!(s.tabs[s.active].n.text, "UPDATED");
            s.open("A.md".into(), w, cx);
            s.open("Parent.md".into(), w, cx);
            s.action(Cmd::Read, w, cx);
            s.action(Cmd::Split(false),w,cx);
            let i=s.page.iter().position(|r|r.callout.is_some()).unwrap();
            s.fold_callout(i,crate::PaneTarget::Secondary,false,cx);
            s.action(Cmd::SwitchGroup,w,cx);
            assert_eq!(s.page[i].callout.as_ref().unwrap().fold,Some(false));
            assert_eq!(s.split.as_ref().unwrap().page[i].callout.as_ref().unwrap().fold,Some(true));
            let task = s.page.iter().find_map(|r| r.task.clone()).unwrap();
            s.action(Cmd::ToggleTask(task), w, cx);
            assert_eq!(s.page[i].callout.as_ref().unwrap().fold,Some(false));
            assert_eq!(s.split.as_ref().unwrap().page[i].callout.as_ref().unwrap().fold,Some(true));
            assert!(s.split.as_ref().unwrap().page.iter().find_map(|r|r.task.as_ref()).unwrap().done);
            let child = dir.join("Tasks.md");
            assert_eq!(fs::read_to_string(&child).unwrap(), "- [x] проверить маяк");
            s.action(Cmd::TaskHistory(false), w, cx);
            assert_eq!(fs::read_to_string(&child).unwrap(), "- [ ] проверить маяк");
            s.action(Cmd::TaskHistory(true), w, cx);
            assert_eq!(fs::read_to_string(&child).unwrap(), "- [x] проверить маяк");
            assert_eq!(
                fs::read_to_string(dir.join("Parent.md")).unwrap(),
                PARENT
            );
            s.action(Cmd::MergeGroups,w,cx);
            let sample=EXAMPLE;
            s.open("Example.md".into(),w,cx);
            assert_eq!(s.page.len(),2);
            let block=s.page[0].code.as_ref().unwrap();
            let header=block.header.as_ref().unwrap();
            assert!(block.last && s.page[0].spans.is_empty());
            assert_eq!(header.language,"rust");
            assert_eq!(&*header.contents,"    // [[Parent]]\n");
            assert_eq!(s.page[1].source_row,3);
            s.jump_in_mode(0,w,cx);
            assert!(s.preview() && s.view_focus.is_focused(w));
            assert_eq!(fs::read_to_string(dir.join("Example.md")).unwrap(),sample);
            let sections=dir.join("Sections.md");
            let original=fs::read(&sections).unwrap();
            s.open("Sections.md".into(),w,cx);
            let rev=s.tabs[s.active].n.rev.clone();
            assert_eq!((s.page[1].heading_level,s.page[2].source_row),(2,3));
            assert_eq!(s.page[0].formats,[(0.."Раз".len(),vault::Format::Strong)]);
            assert_eq!(s.page[1].formats,[(0.."Внутри".len(),vault::Format::Emphasis)]);
            s.drop_heading(&rev,0,4,Default::default(),w,cx);
            let moved="\u{feff}# Два\r\nконец\r\n# **Раз**\r\n_Внутри_\r\n---\r\n🧭";
            assert_eq!(fs::read_to_string(&sections).unwrap(),moved);
            assert!(s.page[0].text=="Два" && s.page[2].text=="Раз");
            s.drop_heading(&rev,0,2,Default::default(),w,cx);
            assert_eq!(fs::read_to_string(&sections).unwrap(),moved);
            s.action(Cmd::TaskHistory(false),w,cx);
            assert_eq!(fs::read(&sections).unwrap(),original);
            s.action(Cmd::TaskHistory(true),w,cx);
            assert_eq!(fs::read_to_string(&sections).unwrap(),moved);
            s.action(Cmd::TaskHistory(false),w,cx);
            assert_eq!(fs::read(&sections).unwrap(),original);
            s.action(Cmd::Read, w, cx);
            s.open("Map.md".into(),w,cx);
            s.action(Cmd::Split(false),w,cx);
            let editor=s.tabs[s.active].e.clone();
            let map="![[./city.svg|50]]";
            editor.update(cx,|e,cx|{
                e.set_value(format!("{map} тест"),w,cx);
                e.set_selected_range_with_direction(1..3,false,cx)
            });
            s.sync_mirror(w,cx);
            let mirror=s.split.as_ref().unwrap().mirror.clone();
            assert_eq!(mirror.read(cx).value().as_ref(),format!("{map} тест"));
            assert_eq!(fs::read_to_string(dir.join("Map.md")).unwrap(),map);
            let count=s.tabs.len();
            s.move_tab(s.active,false,true,None,w,cx);
            assert_ne!(s.tabs[s.active].n.path,"Map.md");
            let index=s.tabs.iter().position(|t|t.n.path=="Map.md").unwrap();
            assert_eq!(s.split.as_ref().unwrap().state.other.len(),1);
            s.move_tab(index,true,false,Some("Parent.md"),w,cx);
            assert!(s.split.is_none());
            assert_eq!(s.tabs[s.active].e,editor);
            assert_eq!(s.tabs.len(),count);
            assert_eq!(s.tabs[s.active+1].n.path,"Parent.md");
            assert_eq!(editor.read(cx).value().as_ref(),format!("{map} тест"));
            assert_eq!(fs::read_to_string(dir.join("Map.md")).unwrap(),map);
            s.move_tab(s.active,false,false,None,w,cx);
            assert_eq!(s.active,count-1);
            s.action(Cmd::Split(false),w,cx);
            let mirror=s.split.as_ref().unwrap().mirror.clone();
            mirror.update(cx,|e,cx|e.set_selected_range_with_direction(4..7,false,cx));
            s.action(Cmd::SwitchGroup,w,cx);
            assert_eq!(s.tabs[s.active].e,editor);
            assert_eq!(editor.read(cx).selections()[0].0,4..7);
            s.action(Cmd::Open("Parent.md".into()),w,cx);
            assert_eq!(s.back.last().unwrap().path(),"Map.md");
            s.action(Cmd::SwitchGroup,w,cx);
            assert_eq!(s.tabs[s.active].n.path,"Map.md");
            assert_eq!(editor.read(cx).selections()[0].0,1..3);
            editor.update(cx,|e,cx|e.set_value(map,w,cx));
            s.action(Cmd::RotateGroups,w,cx);
            s.split.as_mut().unwrap().state.ratio=640;
            s.move_tab(s.active,false,false,Some("Parent.md"),w,cx);
            s.action(Cmd::Stack,w,cx);
            assert!(s.stacked && !s.split.as_ref().unwrap().state.stacked);
            s.action(Cmd::Cycle(true),w,cx);
            assert_eq!(s.tabs[s.active].n.path,"Parent.md");
            s.action(Cmd::Cycle(false),w,cx);
            assert_eq!(s.tabs[s.active].n.path,"Map.md");
            s.action(Cmd::OtherRead,w,cx);
            let other=s.split.as_ref().unwrap();
            assert!(!s.preview() && other.state.reading);
            assert!(other.page.iter().any(|row| row.task.is_some() && row.depth==1));
            other.scroll.set_offset(gpui::point(gpui::px(0.),gpui::px(-32.)));
            assert!(s.save_session(w,cx));
            let saved=s.v.layouts().unwrap().last.unwrap();
            assert!(saved.split.as_ref().unwrap().down);
            let mode=|path: &str| saved.tabs.iter().find(|t|t.path==path).unwrap().reading;
            assert_eq!(mode("Parent.md"),Some(true));
            assert_eq!(mode("Map.md"),Some(false));
            assert_eq!(saved.split.as_ref().unwrap().other[0].reading,Some(false));
            s.action(Cmd::MergeGroups,w,cx);
            s.open("Parent.md".into(),w,cx);
            assert!(s.preview() && !s.page.is_empty());
            s.open("Map.md".into(),w,cx);
            assert!(!s.preview() && s.page.is_empty());
            let mut legacy=saved.clone();
            for v in &mut legacy.tabs {v.reading=None;}
            for v in &mut legacy.split.as_mut().unwrap().other {v.reading=None;}
            s.apply_layout(legacy,w,cx);
            assert!(s.group_tabs().iter().all(|t|!t.reading));
            assert!(s.split.as_ref().unwrap().state.other.iter().all(|v|v.reading==Some(true)));
            assert!(saved.stacked && !saved.split.as_ref().unwrap().stacked);
            s.action(Cmd::Stack,w,cx);
            s.apply_layout(saved,w,cx);
            assert!(s.stacked && !s.split.as_ref().unwrap().state.stacked);
            assert_eq!(s.split.as_ref().unwrap().state.ratio,640);
            assert!(s.group_tabs().windows(2).any(|p|p[0].n.path=="Map.md" && p[1].n.path=="Parent.md"));
            assert_eq!(s.split.as_ref().unwrap().state.selected,"Parent.md");
            assert!(s.split.as_ref().unwrap().state.reading && !s.preview());
            assert_eq!(s.split.as_ref().unwrap().scroll.offset().y,gpui::px(-32.));
            s.action(Cmd::SwitchGroup,w,cx);
            assert!(!s.stacked && s.split.as_ref().unwrap().state.stacked);
            assert!(s.preview() && !s.split.as_ref().unwrap().state.reading);
            assert_eq!(s.tabs[s.active].reading_scroll.offset().y,gpui::px(-32.));
            s.action(Cmd::OtherRead,w,cx);
            assert!(s.preview() && s.split.as_ref().unwrap().state.reading);
            assert_eq!(s.split.as_ref().unwrap().page[0].picture.as_ref().unwrap().path,"city.svg");
            s.action(Cmd::OtherRead,w,cx);
            s.action(Cmd::GoBack,w,cx);
            assert_eq!(s.tabs[s.active].n.path,"Map.md");
            assert!(!s.preview() && s.page.is_empty());
            s.action(Cmd::Close,w,cx);
            assert_eq!(s.tabs[s.active].n.path,"Parent.md");
            assert!(s.preview() && !s.page.is_empty());
            s.action(Cmd::Close,w,cx);
            assert!(s.split.is_none());
            assert!(!s.preview());
            assert!(s.stacked);
            s.action(Cmd::Stack,w,cx);
            assert_eq!(s.tabs[s.active].n.path,"Map.md");
            assert_eq!(s.tabs[s.active+1].n.path,"Parent.md");
            s.action(Cmd::Split(false),w,cx);
            s.move_tab(s.active,false,false,None,w,cx);
            s.action(Cmd::CloseOtherTab,w,cx);
            assert!(s.split.is_none());
            assert_eq!(s.active,s.tabs.len()-1);
            assert_eq!(s.tabs[s.active].n.path,"Map.md");
            s.action(Cmd::Split(false),w,cx);
            s.action(Cmd::Rename,w,cx);
            s.rename.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("Archive/Map",w,cx));
            s.action(Cmd::PlanMove,w,cx);
            let editor_window = w.window_handle();
            cx.spawn_in(w, async move |this, cx| {
                let fixture = if std::env::var("CK_SYNTHETIC_CI").as_deref() == Ok("1") {
                    "../../target/ci-fixture"
                } else {
                    "../../../DebugVault/Originals"
                };
                let originals = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(fixture);
                let lab = tempfile::tempdir().unwrap();
                for path in [
                    "Обзор.md",
                    "Архив/А.md",
                    "Проекты/А.md",
                    "Цикл.md",
                    "Ёж 42.md",
                    "Доска.canvas",
                    "образец.svg",
                    "Реестр.base",
                ] {
                    let dest = lab.path().join(path);
                    fs::create_dir_all(dest.parent().unwrap()).unwrap();
                    fs::copy(originals.join(path), dest).unwrap();
                }
                let mut phase = 712;
                let mut composition_retry=false;
                let mut undoing_extraction=false;
                #[cfg(windows)]
                let mut server=String::new();
                let timings=std::env::var("CK_SEARCH_BENCH").as_deref()==Ok("1");
                let mut bench=None;
                let mut hover_retries=0;
                let frames=std::rc::Rc::new(());
                let mut card_step=0;
                let mut properties_step=0;
                let mut property_scroll_step=0;
                let mut empty_group_step=0;
                #[cfg(windows)] let mut file_step=0;
                #[cfg(windows)] let mut file_wait=0;
                #[cfg(windows)] let mut reader_wait=0;
                #[cfg(not(windows))] let file_step=0;
                let mut pop_step=0;
                #[cfg(windows)] let mut drop_check=row_drop::Check::default();
                let mut form_check=0;
                let mut pane_step=0;
                let mut note_plus=None;
                let mut split_sides=(false,false);
                #[cfg(windows)]
                let mut pdf_size=None;
                #[cfg(windows)]
                let move_frames=std::rc::Rc::new(std::cell::Cell::new(0));
                let mut session=session::Session::new();
                let mut edits=edit_session::Check::new();
                let mut viewport=scroll_session::Check::default();
                let mut reader_scroll=reader_scroll::Check::default();
                #[cfg(windows)]
                let mut visits=visits::Check::default();
                #[cfg(windows)]
                let mut visit_menu=visit_menu::Check::default();
                #[cfg(windows)]
                let mut hit_latency=hit_latency::Check::default();
                #[cfg(windows)]
                let mut modules=core_modules::Check::default();
                #[cfg(windows)]
                let mut canvas_hits=canvas_hits::Check::default();
                #[cfg(windows)]
                let extra=session.extra_ticks()+edits.ticks()+scroll_session::TICKS+reader_scroll::TICKS+visits::TICKS+visit_menu::TICKS+hit_latency::TICKS+core_modules::TICKS+canvas_hits::TICKS;
                #[cfg(not(windows))]
                let extra=session.extra_ticks()+edits.ticks()+scroll_session::TICKS+reader_scroll::TICKS+180;
                let mut stale_canvas=None;
                let mut previous_phase=phase;
                let mut waiting=0;
                let mut copy_started=false;
                #[cfg(windows)]
                let mut copy_editor=None;
                let mut copy_window=None;
                // Include the grid gestures and the final dispatch that closes phase 113.
                // Per-phase retry limits still apply independently.
                for tick in 0..if timings{1480}else{1340+extra} {
                    if phase==previous_phase{waiting+=1}else{waiting=0;previous_phase=phase}
                    if (590..=776).contains(&phase){
                        if waiting==0 || waiting%10==0{eprintln!("Figure phase {phase}, tick {tick}, wait {waiting}");}
                        if waiting>70{break}
                    }
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(300))
                        .await;
                    // A timer alone cannot guarantee that a queued press, release
                    // and subsequent layout have run in each participating window.
                    let mut stalled=0;
                    while std::rc::Rc::strong_count(&frames)>1 {
                        assert!(stalled<250,"Frame timeout before phase {phase}");
                        cx.background_executor().timer(std::time::Duration::from_millis(20)).await;
                        stalled+=1;
                    }
                    if stalled>0 {eprintln!("Waited for frames before phase {phase}: {stalled}");}
                    let done = editor_window.update(cx, |_,w,cx| this.update(cx, |s,cx| {
    if s.recovery_in_progress() || s.review.as_ref().is_some_and(|r| r.saving) || s.move_progress.is_some() || s.rename.as_ref().is_some_and(|r|r.planning()){return false}
    match phase{
        712=>{
            let plan=s.rename.as_ref().unwrap().plan.as_ref().unwrap();
            assert_eq!(plan.count(),1);
            assert!(plan.details()[0].contains("./city.svg → ../city.svg"));
            s.action(Cmd::ApplyMove(vault::LinkPolicy::Once),w,cx);
            assert!(s.move_progress.is_some());
            assert!(!s.save_session(w,cx));
            s.action(Cmd::UndoMove,w,cx);
            assert!(s.move_progress.is_some());
            phase=713;return false
        }
        713=>{
            assert_eq!(s.tabs[s.active].n.path,"Archive/Map.md");
            assert_eq!(s.split.as_ref().unwrap().state.selected,"Archive/Map.md");
            assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),"![[../city.svg|50]]");
            s.action(Cmd::UndoMove,w,cx);
            assert!(s.move_progress.is_some());
            phase=714;return false
        }
        714=>{
            assert_eq!(s.tabs[s.active].n.path,"Map.md");
            assert_eq!(s.split.as_ref().unwrap().state.selected,"Map.md");
            s.action(Cmd::MergeGroups,w,cx);
            assert_eq!(fs::read_to_string(dir.join("Map.md")).unwrap(),"![[./city.svg|50]]");
            s.open("A.md".into(), w, cx);
            fs::rename(&file, dir.join("Moved.md")).unwrap();

            phase=0;return false
        }
        715=>{
            s.action(Cmd::ApplyMove(vault::LinkPolicy::Once),w,cx);
            phase=655;return false
        }
        _=>{}
    }
                            if phase==127{
                                // This fixture uses an empty query and has no search results.
                                #[cfg(windows)] let mixed=lab.path().join("mixed-tabs");
                                if file_step==0{
                                    assert!(s.board.is_none() && s.boards.is_empty());
                                    assert_eq!(fs::read(originals.join("Доска.canvas")).unwrap(),fs::read(lab.path().join("Доска.canvas")).unwrap());
                                    let clean=lab.path().join("Только холст");
                                    fs::create_dir(&clean).unwrap();
                                    fs::write(clean.join("Старт.canvas"),"{}").unwrap();
                                    s.apply_layout(Default::default(),w,cx);
                                    s.v=vault::Vault::open(&clean).unwrap().into();
                                    s.startup_with(Ok(Default::default()),w,cx);
                                    assert!(s.tabs.is_empty());
                                    assert_eq!(s.board.as_ref().unwrap().path,"Старт.canvas");
                                    assert!(s.save_session(w,cx));
                                    s.action(Cmd::Close,w,cx);
                                    assert!(s.boards.is_empty());
                                    s.startup_with(s.v.layouts(),w,cx);
                                    assert_eq!(s.board.as_ref().unwrap().path,"Старт.canvas");
                                    assert_eq!(fs::read(clean.join("Старт.canvas")).unwrap(),b"{}");
                                    let clean=lab.path().join("W05");
                                    for path in ["Обзор.md","Архив/А.md","Проекты/А.md","Цикл.md","Ёж 42.md","Доска.canvas","образец.svg","Реестр.base"]{
                                        let dest=clean.join(path);
                                        fs::create_dir_all(dest.parent().unwrap()).unwrap();
                                        fs::copy(originals.join(path),dest).unwrap();
                                    }
                                    s.apply_layout(Default::default(),w,cx);
                                    let blank_dir=lab.path().join("pathless");
                                    fs::create_dir(&blank_dir).unwrap();
                                    fs::write(blank_dir.join("Обзор.md"),"Обзор").unwrap();
                                    s.v=vault::Vault::open(&blank_dir).unwrap().into();
                                    s.layouts=Default::default();
                                    s.recent_documents.clear();
                                    s.workspace=s.v.workspace().unwrap();
                                    empty_groups::pathless(s,w,cx);
                                #[cfg(windows)] { file_tabs::start(&mixed,s,w,cx);
                                file_step=1;
                                return false}
                                }
                                #[cfg(windows)] if matches!((file_step,s.files_out.len()),(39,0)|(40,0..=1)|(41..=42,0..=2)|(43,1..)|(44,0)|(45,1..)){file_wait+=1;assert!(file_wait<35,"Waiting at file step {file_step}, open {:?}, {}",s.files_out.keys(),s.status);return false}
                                #[cfg(windows)] if !file_tabs::reader_ready(file_step,s,cx) || (matches!(file_step,207|213) && !sidebar_pins::scrolled(s,w,cx,file_step==213)) {
                                    reader_wait+=1;
                                    let limit=if matches!(file_step,207|213){65}else{30};
                                    assert!(reader_wait<limit,"Waiting at reader step {file_step}, {}",s.status);
                                    return false;
                                }
                                #[cfg(windows)] {reader_wait=0;}
                                #[cfg(windows)] if !file_tabs::advance(file_step,&mixed,s,w,cx){
                                    file_step+=1;
                                    return false
                                }
                                let clean=lab.path().join("W05");
                                s.apply_layout(Default::default(),w,cx);
                                s.v=vault::Vault::open(&clean).unwrap().into();
                                s.workspace=s.v.workspace().unwrap();
                                s.startup_with(Ok(Default::default()),w,cx);
                                TREE_POINTS.with_borrow_mut(|p| p.remove(&188520));
                                s.action(Cmd::Open("Реестр.base".into()),w,cx);
                                phase=130;
                                return false
                            }
                            if phase==130{
                                let view=s.base.as_ref().unwrap();
                                let Some(data)=&view.data else{return false};
                                let doc=data.as_ref().unwrap();
                                let table=doc.table.as_ref().unwrap();
                                assert_eq!(doc.views,["Заметки"]);
                                assert_eq!(table.rows.len(),5);
                                // The pinned header is outside the scrollable data rows.
                                let Some(pos)=TREE_POINTS.with_borrow(|p| p.get(&188520).copied()) else{return false};
                                w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
                                cx.notify();phase=133;
                                return false
                            }
                            if phase==133{
                                let view=s.base.as_ref().unwrap();
                                let table=view.data.as_ref().unwrap().as_ref().unwrap().table.as_ref().unwrap();
                                assert!(table.rows.windows(2).all(|p|p[0].cells[0]<=p[1].cells[0]));
                                let idx=table.rows.iter().position(|r|r.cells==["Обзор","/","007"]).unwrap();
                                let Some(row)=view.scroll.bounds_for_item(idx) else{return false};
                                let pos=gpui::point(row.left()+gpui::px(55.),row.center().y);
                                assert!(view.scroll.bounds().contains(&pos));
                                w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
                                cx.notify();
                                phase=131;
                                return false
                            }
                            if phase==131{
                                assert!(s.base.is_none());
                                assert_eq!(s.tabs[s.active].n.path,"Обзор.md");
                                s.action(Cmd::Link("Обзор.md".into(),"Реестр.base|Таблица".into()),w,cx);
                                assert_eq!(s.bases.len(),1);
                                assert!(s.save_session(w,cx),"{:?}",s.layout_error);
                                let layout=s.v.layouts().unwrap().last.unwrap();
                                assert!(layout.bases[0].active);
                                s.action(Cmd::Close,w,cx);
                                s.apply_layout(layout,w,cx);
                                phase=132;
                                return false
                            }
                            if phase==132{
                                let view=s.base.as_ref().unwrap();
                                let Some(data)=&view.data else{return false};
                                assert_eq!(data.as_ref().unwrap().table.as_ref().unwrap().rows.len(),5);
                                s.action(Cmd::Delete,w,cx);
                                assert!(s.deleting.is_none());
                                s.change_setting(super::settings::Setting::Bases,w,cx).unwrap();
                                assert!(s.bases.is_empty()&&s.base.is_none());
                                s.action(Cmd::Open("Реестр.base".into()),w,cx);
                                assert!(s.base.is_none());
                                s.change_setting(super::settings::Setting::Bases,w,cx).unwrap();
                                let clean=lab.path().join("W05");
                                for path in ["Обзор.md","Архив/А.md","Проекты/А.md","Цикл.md","Ёж 42.md","Доска.canvas","образец.svg","Реестр.base"]{
                                    assert_eq!(fs::read(originals.join(path)).unwrap(),fs::read(clean.join(path)).unwrap());
                                }
                                fs::write(clean.join("Расчёт.base"),CALC).unwrap();
                                s.v=vault::Vault::open(&clean).unwrap().into();
                                s.action(Cmd::Open("Расчёт.base".into()),w,cx);
                                phase=134;
                                return false
                            }
                            if (134..=140).contains(&phase){
                                let view=s.base.as_ref().unwrap();
                                let Some(data)=&view.data else{return false};
                                let doc=data.as_ref().unwrap();
                                assert_eq!(doc.views,["Все","Группы","Цикл","Плитки","Список"]);
                                assert_eq!(doc.source,CALC);
                                let target=match phase{
                                    134=>{
                                        assert_eq!(doc.table.as_ref().unwrap().summaries[&0][0],"Filled · 5");
                                        assert_eq!(doc.table.as_ref().unwrap().rows.len(),5);
                                        1
                                    }
                                    135=>{
                                        assert_eq!(view.index,1);
                                        let table=doc.table.as_ref().unwrap();
                                        assert_eq!(table.rows.len(),2);
                                        assert_eq!(table.summaries[&1][2],"Sum · 2");
                                        assert_eq!(table.rows[0].cells,["А","ПРОЕКТЫ","2"]);
                                        assert_eq!(table.rows[1].cells,["А","АРХИВ","2"]);
                                        assert_eq!(table.rows[0].group.as_deref(),Some("ПРОЕКТЫ"));
                                        assert!(view.scroll.bounds_for_item(4).is_some());
                                        2
                                    }
                                    136=>{
                                        assert_eq!(view.index,2);
                                        assert!(doc.table.as_ref().unwrap_err().contains("Циклическая"));
                                        1
                                    }
                                    137=>{
                                        assert_eq!(view.index,1);
                                        assert!(s.save_session(w,cx));
                                        let stored=s.v.layouts().unwrap().last.unwrap();
                                        assert_eq!(stored.bases[0].view,1);
                                        s.apply_layout(stored,w,cx);
                                        phase=138;
                                        return false
                                    }
                                    138=>{
                                        assert_eq!(view.index,1);
                                        assert_eq!(doc.table.as_ref().unwrap().rows.len(),2);
                                        assert_eq!(fs::read(lab.path().join("W05/Расчёт.base")).unwrap(),CALC.as_bytes());
                                        3
                                    }
                                    139=>{
                                        assert_eq!(view.index,3);
                                        assert_eq!(doc.table.as_ref().unwrap().rows.len(),2);
                                        if s.pictures.dimensions("образец.svg")!=Some((80,32)){return false}
                                        let first=view.scroll.bounds_for_item(0).unwrap();
                                        let Some(metrics) = view.card_metrics() else { return false };
                                        let width = f32::from(view.scroll.bounds().size.width);
                                        let columns = ((width + 12.) / (160. + 12.)).round().max(1.);
                                        assert_eq!(metrics["columns"], columns as usize);
                                        let reported = metrics["width"].as_f64().unwrap() as f32;
                                        assert!(((reported + 12.) * columns - 12. - width).abs() < 1.);
                                        assert!((f32::from(first.size.width) - reported).abs() <= 1.);
                                        assert!(first.size.height>gpui::px(80.));
                                        assert!(first.center().x<view.scroll.bounds_for_item(1).unwrap().center().x);
                                        4
                                    }
                                    140=>{
                                        assert_eq!(view.index,4);
                                        let rows=&doc.table.as_ref().unwrap().rows;
                                        assert_eq!(rows.len(),2);
                                        assert_eq!(rows[0].path,"Проекты/А.md");
                                        assert_eq!(rows[1].path,"Архив/А.md");
                                        let pos=view.scroll.bounds_for_item(1).unwrap().center();
                                        w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
                                        cx.notify();phase=141;
                                        return false
                                    }
                                    _=>unreachable!()
                                };
                                let Some(tab)=view.choices.bounds_for_item(target) else{return false};
                                let pos=tab.center();
                                assert!(view.choices.bounds().contains(&pos));
                                w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
                                cx.notify();phase+=1;
                                return false
                            }
                            if phase==141{
                                assert!(s.base.is_none());
                                assert_eq!(s.tabs[s.active].n.path,"Проекты/А.md");
                                let clean=lab.path().join("W05");
                                for path in ["Обзор.md","Архив/А.md","Проекты/А.md","Цикл.md","Ёж 42.md","Доска.canvas","образец.svg","Реестр.base"]{
                                    assert_eq!(fs::read(originals.join(path)).unwrap(),fs::read(clean.join(path)).unwrap());
                                }
                                assert_eq!(fs::read(clean.join("Расчёт.base")).unwrap(),CALC.as_bytes());
                                std::sync::Arc::make_mut(&mut s.v).create("Заготовка.md","# {{title}}").unwrap();
                                let old=s.v.workspace().unwrap();
                                let mut next=old.clone();
                                next.journal.unique_template="Заготовка.md".into();
                                next.journal.unique_format="[Идеи]/YYYYMMDDHHmm".into();
                                next.journal.excluded="Архив | Проекты | Цикл.md | Ёж 42.md | Заготовка.md | Идеи".into();
                                s.v.validate_unique(&next.journal).unwrap();
                                s.v.save_workspace(&old,&next).unwrap();
                                s.workspace=s.v.workspace().unwrap();
                                assert_eq!(s.workspace,next);
                                s.action(Cmd::Palette,w,cx);
                                s.picker.as_ref().unwrap().input.update(cx,|i,cx|i.set_value("уникальную",w,cx));
                                phase=142;
                                return false
                            }
                            if phase==142 || phase==144 {
                                let p=s.picker.as_ref().unwrap();
                                assert_eq!(p.rows.len(),1);
                                assert!(matches!((phase,&p.rows[0].1),(142,Cmd::UniqueNote)|(144,Cmd::RandomNote)));
                                w.on_next_frame(move|w,cx|key("enter",w,cx));
                                cx.notify();phase+=1;
                                return false
                            }
                            if phase==143{
                                let path=s.tabs[s.active].n.path.clone();
                                assert!(path.starts_with("Идеи/"),"{path} · {}",s.status);
                                let title=path.strip_prefix("Идеи/").unwrap().strip_suffix(".md").unwrap();
                                assert_eq!(title.len(),12);
                                assert_eq!(s.tabs[s.active].n.text,format!("# {title}"));
                                s.action(Cmd::UniqueNote,w,cx);
                                assert_ne!(path,s.tabs[s.active].n.path);
                                assert_eq!(fs::read_to_string(lab.path().join("W05").join(&path)).unwrap(),format!("# {title}"));
                                s.action(Cmd::Palette,w,cx);
                                s.picker.as_ref().unwrap().input.update(cx,|i,cx|i.set_value("случайную",w,cx));
                                phase=144;
                                return false
                            }
                            if phase==145{
                                assert_eq!(s.tabs[s.active].n.path,"Обзор.md");
                                s.change_setting(super::settings::Setting::RandomNote,w,cx).unwrap();
                                s.change_setting(super::settings::Setting::UniqueNote,w,cx).unwrap();
                                assert!(s.commands("случайную").is_empty());
                                assert!(s.commands("уникальную").is_empty());
                                s.action(Cmd::UniqueNote,w,cx);
                                s.action(Cmd::RandomNote,w,cx);
                                assert_eq!(s.tabs[s.active].n.path,"Обзор.md");
                                assert_eq!(fs::read_dir(lab.path().join("W05/Идеи")).unwrap().count(),2);
                                assert_eq!(fs::read_to_string(lab.path().join("W05/Заготовка.md")).unwrap(),"# {{title}}");
                                let v=std::sync::Arc::make_mut(&mut s.v);
                                v.create("Цель.md","введение\n\nЗдесь ^part\n\nхвост").unwrap();
                                v.create("Сноски.md",&format!("[[Цель#^part|Предпросмотр]]\n[^а] проверка\n{}[^а]: A","строка\n".repeat(75))).unwrap();
                                s.action(Cmd::Open("Сноски.md".into()),w,cx);
                                if !s.preview(){s.action(Cmd::Read,w,cx);}
                                assert_eq!(s.page[1].text,"[1] проверка");
                                assert_eq!(s.page.last().unwrap().text,"1. A  ↩");
                                phase=146;
                                return false
                            }
                            if phase==146 {
                                let rect=s.tabs[s.active].reading_scroll.bounds_for_item(0).unwrap();
                                let position=gpui::point(rect.left()+gpui::px(30.),rect.center().y);
                                w.on_next_frame(move|w,cx|{
                                    w.dispatch_event(gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent{position,pressed_button:None,modifiers:Default::default()}),cx);
                                });
                                cx.notify();phase=147;
                                return false
                            }
                            if phase==147 {
                                let Some(result)=s.hover.as_ref().and_then(|h|h.result.as_ref()) else {return false};
                                let excerpt=result.as_ref().unwrap();
                                assert_eq!(excerpt.text,"Здесь ^part");
                                assert_eq!(excerpt.path,"Цель.md");
                                assert_eq!(s.tabs[s.active].n.path,"Сноски.md");
                                assert!(s.hover_card(None,w,cx).is_some());
                                s.change_setting(super::settings::Setting::PagePreview,w,cx).unwrap();
                                assert!(s.hover.is_none());
                                let rect=s.tabs[s.active].reading_scroll.bounds_for_item(1).unwrap();
                                let pos=gpui::point(rect.left()+gpui::px(16.),rect.center().y);
                                w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
                                cx.notify();phase=148;
                                return false
                            }
                            if phase==148{
                                let scroll=&s.tabs[s.active].reading_scroll;
                                assert!(scroll.offset().y<gpui::px(-250.),"{:?}",scroll.offset());
                                let rect=scroll.bounds_for_item(s.page.len()-1).unwrap();
                                let x=RETURN_LAYOUT.with_borrow(|saved|{
                                    let (layout,index)=saved.as_ref().unwrap();
                                    layout.position_for_index(*index).unwrap().x+gpui::px(2.)
                                });
                                let pos=gpui::point(x,rect.center().y+scroll.offset().y);
                                assert!(scroll.bounds().contains(&pos));
                                w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
                                cx.notify();phase=149;
                                return false
                            }
                            if phase==149{
                                let scroll=&s.tabs[s.active].reading_scroll;
                                assert!(scroll.offset().y>gpui::px(-80.),"{:?}",scroll.offset());
                                s.action(Cmd::Footnotes,w,cx);
                                assert!(s.right&&s.footnote_panel);
                                phase=150;return false
                            }
                            if phase==150 {
                                let t=&s.tabs[s.active];
                                let id=t.e.entity_id();
                                let src=t.e.read(cx).text().clone();
                                let range=vault::footnotes(&src.to_string())[0].body.clone();
                                s.edit_footnote(id,&src,range.clone(),w,cx);
                                assert!(!s.preview());
                                assert_eq!(s.tabs[s.active].e.read(cx).selected_range(),range);
                                s.tabs[s.active].e.update(cx,|e,cx|e.replace("ответ",w,cx));
                                assert!(s.sync(w,cx));
                                assert!(fs::read_to_string(lab.path().join("W05/Сноски.md")).unwrap().ends_with("[^а]: ответ"));
                                s.change_setting(super::settings::Setting::Footnotes,w,cx).unwrap();
                                assert!(!s.footnote_panel && s.commands("Показать сноски").is_empty());
                                assert_eq!(fs::read_to_string(lab.path().join("W05/Цель.md")).unwrap(),"введение\n\nЗдесь ^part\n\nхвост");
                                s.change_setting(super::settings::Setting::PagePreview,w,cx).unwrap();
                                s.tabs[s.active].e.update(cx,|e,cx|e.set_cursor_position(gpui_component::input::Position::new(1,0),w,cx));
                                phase=151;
                                return false
                            }
                            if phase==151||phase==153{
                                let e=s.tabs[s.active].e.read(cx);
                                let src=e.value();
                                let start=src.find("Предпросмотр").unwrap();
                                let position=e.range_to_bounds(&(start..start+"Предпросмотр".len())).unwrap().center();
                                let event=gpui::MouseMoveEvent{position,pressed_button:None,modifiers:Default::default()};
                                assert!(s.tabs[s.active].hover_link(&event,cx).is_none());
                                let event=gpui::MouseMoveEvent{modifiers:gpui::Modifiers{control:true,..Default::default()},..event};
                                if s.tabs[s.active].hover_link(&event,cx).is_none(){return false}
                                w.on_next_frame(move|w,cx|{w.dispatch_event(gpui::PlatformInput::MouseMove(event),cx);});
                                cx.notify();phase+=1;
                                return false
                            }
                            if phase==152||phase==154{
                                // A pointer leave during relayout can cancel the dispatched hover.
                                // Recompute the hit box only for a dismissed preview, never a pending one.
                                if s.hover.is_none() && hover_retries<3{
                                    hover_retries+=1;
                                    eprintln!("Retry hover in phase {phase}");
                                    phase-=1;cx.notify();return false
                                }
                                let Some(result)=s.hover.as_ref().and_then(|h|h.result.as_ref()) else{return false};
                                hover_retries=0;
                                assert_eq!(result.as_ref().unwrap().text,"Здесь ^part");
                                assert_eq!(s.workspace.live,phase==152);
                                if phase==152{
                                    s.change_setting(super::settings::Setting::Live,w,cx).unwrap();
                                    phase=153;return false
                                }
                                assert_eq!(s.tabs[s.active].n.path,"Сноски.md");
                                std::sync::Arc::make_mut(&mut s.v).create("Команды.md","🧭 Текст").unwrap();
                                s.edit_note("Команды.md".into(),w,cx);
                                let pin=super::hotkeys::Command::lookup(&Cmd::Templates).unwrap();
                                let date=super::hotkeys::Command::lookup(&Cmd::Clock(false)).unwrap();
                                for change in [super::settings::Setting::PinCommand(pin),super::settings::Setting::PinCommand(date),super::settings::Setting::RaiseCommand(date)]{
                                    s.change_setting(change,w,cx).unwrap();
                                }
                                assert_eq!(s.v.workspace().unwrap().pinned_commands,["date","templates"]);
                                phase=155;
                                return false
                            }
                            if (155..=172).contains(&phase){
                                let editor=s.tabs[s.active].e.clone();
                                let original="🧭 Текст";
                                let next=match phase{
                                    155=>{
                                        assert!(editor.read(cx).focus_handle(cx).is_focused(w));
                                        editor.update(cx,|e,cx|e.set_selected_range(0..0,cx));
                                        "/"
                                    }
                                    156=>{
                                        let p=s.picker.as_ref().unwrap();
                                        assert!(matches!(p.mode,super::picker::Mode::Slash(_)));
                                        assert!(matches!(p.rows[0].1,Cmd::Clock(false)));
                                        assert_eq!(editor.read(cx).value().as_ref(),original);
                                        p.input.update(cx,|q,cx|q.set_value("згл",w,cx));
                                        "down"
                                    }
                                    157=>{
                                        let p=s.picker.as_ref().unwrap();
                                        assert_eq!(p.index,1);
                                        assert!(matches!(p.rows[1].1,Cmd::Lines(vault::LineStyle::H2)));
                                        assert_eq!(fs::read_to_string(lab.path().join("W05/Команды.md")).unwrap(),original);
                                        "enter"
                                    }
                                    158=>{
                                        assert!(s.picker.is_none());
                                        assert_eq!(editor.read(cx).value().as_ref(),"## 🧭 Текст");
                                        assert_eq!(s.v.workspace().unwrap().recent_commands[0],"heading-2");
                                        "ctrl-z"
                                    }
                                    159=>{
                                        assert_eq!(editor.read(cx).value().as_ref(),original);
                                        editor.update(cx,|e,cx|e.set_selected_range(5..5,cx));
                                        "/"
                                    }
                                    160=>{
                                        let p=s.picker.as_ref().unwrap();
                                        p.input.update(cx,|q,cx|q.set_value("тест",w,cx));
                                        "escape"
                                    }
                                    161=>{
                                        assert!(s.picker.is_none());
                                        assert_eq!(editor.read(cx).selected_range(),5..5);
                                        assert_eq!(editor.read(cx).value().as_ref(),original);
                                        "/"
                                    }
                                    162=>{
                                        let p=s.picker.as_ref().unwrap();
                                        p.input.update(cx,|q,cx|q.set_value("tmp",w,cx));
                                        "space"
                                    }
                                    163=>{
                                        assert!(s.picker.is_none());
                                        assert_eq!(editor.read(cx).value().as_ref(),"🧭 /tmp Текст");
                                        "ctrl-z"
                                    }
                                    164=>{
                                        assert_eq!(editor.read(cx).value().as_ref(),original);
                                        s.change_setting(super::settings::Setting::Live,w,cx).unwrap();
                                        editor.update(cx,|e,cx|e.set_selected_range(0..0,cx));
                                        "/"
                                    }
                                    165=>{
                                        let p=s.picker.as_ref().unwrap();
                                        p.input.update(cx,|q,cx|q.set_value("згл3",w,cx));
                                        editor.update(cx,|e,cx|e.set_selected_range(5..5,cx));
                                        "enter"
                                    }
                                    166=>{
                                        assert!(!s.picker.as_ref().unwrap().error.is_empty());
                                        assert_eq!(editor.read(cx).value().as_ref(),original);
                                        "escape"
                                    }
                                    167=>{
                                        assert!(s.picker.is_none());
                                        s.change_setting(super::settings::Setting::Slash,w,cx).unwrap();
                                        "/"
                                    }
                                    168=>{
                                        assert!(s.picker.is_none());
                                        assert_eq!(editor.read(cx).value().as_ref(),"🧭 /Текст");
                                        "ctrl-z"
                                    }
                                    169=>{
                                        assert_eq!(editor.read(cx).value().as_ref(),original);
                                        "ctrl-p"
                                    }
                                    170=>{
                                        let p=s.picker.as_ref().unwrap();
                                        assert!(matches!(p.mode,super::picker::Mode::Palette));
                                        assert!(matches!(p.rows[2].1,Cmd::Lines(vault::LineStyle::H2)));
                                        p.input.update(cx,|q,cx|q.set_value("згл3",w,cx));
                                        "enter"
                                    }
                                    171=>{
                                        assert_eq!(editor.read(cx).value().as_ref(),"### 🧭 Текст");
                                        "ctrl-z"
                                    }
                                    172=>{
                                        assert_eq!(editor.read(cx).value().as_ref(),original);
                                        assert!(s.sync(w,cx));
                                        assert_eq!(fs::read_to_string(lab.path().join("W05/Команды.md")).unwrap(),original);
                                        s.change_setting(super::settings::Setting::ClearRecent,w,cx).unwrap();
                                        s.change_setting(super::settings::Setting::Palette,w,cx).unwrap();
                                        assert!(s.v.workspace().unwrap().recent_commands.is_empty());
                                        assert!(!s.enabled(&Cmd::Palette));
                                        phase=173;return false
                                    }
                                    _=>unreachable!()
                                };
                                w.on_next_frame(move|w,cx|key(next,w,cx));
                                cx.notify();phase+=1;
                                return false
                            }
                            if (173..=180).contains(&phase){
                                let clean=lab.path().join("W05");
                                let original="До\n# Раздел\nТекст 🌱\n# После\nКонец";
                                let collection="---\nx: 007\n---\nСтарое";
                                let incoming="[[Замысел#Раздел|ссылка]]";
                                match phase{
                                    173=>{
                                        s.change_setting(super::settings::Setting::Palette,w,cx).unwrap();
                                        let v=std::sync::Arc::make_mut(&mut s.v);
                                        v.create("Замысел.md",original).unwrap();
                                        v.create("Сборник.md",collection).unwrap();
                                        v.create("Входящая.md",incoming).unwrap();
                                        s.edit_note("Замысел.md".into(),w,cx);
                                        let selected=original.find('#').unwrap()..original.find("# После").unwrap();
                                        s.tabs[s.active].e.update(cx,|e,cx|e.set_selected_range(selected,cx));
                                        assert_eq!(s.commands("Извлечь выделение").len(),1);
                                        s.action(Cmd::Compose(true),w,cx);
                                        s.picker.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("Отдельно",w,cx));
                                    }
                                    174=>{
                                        w.on_next_frame(move|w,cx|key("ctrl-enter",w,cx));
                                    }
                                    175|178=>{
                                        let p=s.picker.as_ref().unwrap();
                                        if phase==178 && composition_retry && !p.error.is_empty(){
                                            assert!(p.error.contains("устарел"),"{}",p.error);
                                            assert!(p.review.is_none());
                                            if p.pending{return false;}
                                            assert_eq!(p.input.read(cx).value().as_ref(),"Сборник");
                                            assert_eq!(p.rows.len(),1);
                                            assert_eq!(fs::read_to_string(clean.join("Входящая.md")).unwrap(),"Изменено извне");
                                            fs::write(clean.join("Входящая.md"),incoming).unwrap();
                                            eprintln!("Composer stale preview rejected, query and target retained OK");
                                            w.on_next_frame(move|w,cx|key("shift-enter",w,cx));
                                            return false;
                                        }
                                        assert!(p.error.is_empty(),"{}",p.error);
                                        let Some(plan)=&p.review else{return false};
                                        assert_eq!(plan.files().count(),3);
                                        assert_eq!(fs::read_to_string(clean.join("Замысел.md")).unwrap(),original);
                                        assert_eq!(fs::read_to_string(clean.join("Сборник.md")).unwrap(),collection);
                                        if phase==175 {
                                            assert!(!clean.join("Отдельно.md").exists());
                                            assert_eq!(plan.preview(),"# Раздел\nТекст 🌱\n");
                                        }else{
                                            assert!(plan.preview().starts_with("---\nx: 007\n---\nДо\n"));
                                        }
                                        if phase==178 && !composition_retry{
                                            composition_retry=true;
                                            fs::write(clean.join("Входящая.md"),"Изменено извне").unwrap();
                                            s.confirm_composition(w,cx);
                                            assert!(s.move_progress.is_some());
                                            return false;
                                        }
                                        w.on_next_frame(move|w,cx|key("enter",w,cx));
                                    }
                                    176=>{
                                        if !undoing_extraction {
                                        assert!(s.picker.is_none(),"{}",s.status);
                                        assert_eq!(s.tabs[s.active].n.path,"Отдельно.md","{}",s.status);
                                        assert_eq!(fs::read_to_string(clean.join("Входящая.md")).unwrap(),"[[Отдельно#Раздел|ссылка]]");
                                        assert_eq!(fs::read_to_string(clean.join("Замысел.md")).unwrap(),"До\n[[Отдельно]]\n# После\nКонец");
                                        s.action(Cmd::UndoComposition,w,cx);
                                        assert!(s.move_progress.is_some());
                                        undoing_extraction=true;
                                        return false;
                                        }
                                        assert_eq!(s.tabs[s.active].n.path,"Замысел.md","{}",s.status);
                                        assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),original);
                                        assert!(!clean.join("Отдельно.md").exists());
                                        s.action(Cmd::Compose(false),w,cx);
                                        s.picker.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("Сборник",w,cx));
                                    }
                                    177=>{
                                        let p=s.picker.as_ref().unwrap();
                                        if p.pending{return false}
                                        assert_eq!(p.rows.len(),1);
                                        w.on_next_frame(move|w,cx|key("shift-enter",w,cx));
                                    }
                                    179=>{
                                        assert_eq!(s.tabs[s.active].n.path,"Сборник.md","{}",s.status);
                                        assert!(!clean.join("Замысел.md").exists());
                                        assert_eq!(fs::read_to_string(clean.join("Входящая.md")).unwrap(),"[[Сборник#Раздел|ссылка]]");
                                        assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),format!("---\nx: 007\n---\n{original}\n\nСтарое"));
                                        s.action(Cmd::UndoComposition,w,cx);
                                    }
                                    180=>{
                                        assert!(s.sync(w,cx));
                                        assert_eq!(s.tabs[s.active].n.path,"Замысел.md");
                                        for (name,src) in [("Замысел.md",original),("Сборник.md",collection),("Входящая.md",incoming)]{
                                            assert_eq!(fs::read_to_string(clean.join(name)).unwrap(),src)
                                        }
                                        s.change_setting(super::settings::Setting::Composer,w,cx).unwrap();
                                        assert!(s.commands("Извлечь выделение").is_empty());
                                        phase=181;return false
                                    }
                                    _=>unreachable!()
                                }
                                phase+=1;cx.notify();return false
                            }
                            if (181..=195).contains(&phase){
                                let content=format!("---\nkey: 007\n---\n# Презентация\n\n**тема**\n---\n~~~rs\n---\n~~~\n![[образец.svg]]\n---\n- [ ] дело\n{}", "строка\n".repeat(70));
                                let range=content.find("тема").unwrap()..content.find("тема").unwrap()+"тема".len();
                                let index=s.slides.as_ref().map(|show|show.index);
                                let send=match phase{
                                    181=>{
                                        std::sync::Arc::make_mut(&mut s.v).create("Показ.md",&content).unwrap();
                                        s.edit_note("Показ.md".into(),w,cx);
                                        s.tabs[s.active].e.update(cx,|e,cx|e.set_selected_range(range,cx));
                                        "ctrl-p"
                                    }
                                    182=>{
                                        let p=s.picker.as_ref().unwrap();
                                        p.input.update(cx,|q,cx|q.set_value("Начать презентацию",w,cx));
                                        "enter"
                                    }
                                    183=>{
                                        assert_eq!(index,Some(0),"{}",s.status);
                                        let lines=&s.slides.as_ref().unwrap().rows;
                                        assert!(lines.iter().any(|l|l.heading && l.text=="Презентация"));
                                        assert!(!lines.iter().any(|l|l.text.contains("007")));
                                        "left"
                                    }
                                    184=>{assert_eq!(index,Some(0));"right"}
                                    185=>{
                                        assert_eq!(index,Some(1));
                                        if s.pictures.dimensions("образец.svg")!=Some((80,32)){return false}
                                        assert!(s.slides.as_ref().unwrap().rows.iter().any(|r|r.code.is_some() && r.text=="---"));
                                        "space"
                                    }
                                    186=>{
                                        assert_eq!(index,Some(2));
                                        let slide=s.slides.as_ref().unwrap();
                                        assert!(slide.rows.iter().any(|r|r.task.is_some()));
                                        assert!(slide.scroll.max_offset().y>gpui::px(100.));
                                        slide.scroll.set_offset(gpui::point(gpui::px(0.),gpui::px(-100.)));
                                        "right"
                                    }
                                    187=>{assert_eq!(index,Some(2));assert_eq!(s.slides.as_ref().unwrap().scroll.offset().y,gpui::px(-100.));"left"}
                                    188=>{assert_eq!(index,Some(1));assert_eq!(s.slides.as_ref().unwrap().scroll.offset().y,gpui::px(0.));"x"}
                                    189=>{assert_eq!(index,Some(1));"escape"}
                                    190=>{
                                        assert!(index.is_none());
                                        let e=s.tabs[s.active].e.read(cx);
                                        assert!(e.focus_handle(cx).is_focused(w));
                                        assert_eq!(e.selected_range(),range);
                                        assert_eq!(e.value().as_ref(),content);
                                        s.change_setting(super::settings::Setting::Theme,w,cx).unwrap();
                                        s.action(Cmd::Read,w,cx);
                                        SLIDE_MENU.with(|p|p.set(None));
                                        s.action(Cmd::Menu,w,cx);
                                        ""
                                    }
                                    191=>{
                                        assert!(s.tab_menu);
                                        let pos=SLIDE_MENU.with(|p|p.get().unwrap());
                                        if !MENU_SCROLL.with(|scroll|scroll.bounds().contains(&pos)) {
                                            assert!(waiting<10,"Slides menu item outside scroll viewport");
                                            let index=s.document_menu_rows(cx).iter().position(|(_,_,c)| matches!(c,Cmd::Slides)).unwrap();
                                            MENU_SCROLL.with(|scroll|scroll.scroll_to_item(index));
                                            w.refresh();
                                            return false;
                                        }
                                        w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
                                        ""
                                    }
                                    192..=194=>{
                                        let (expected,x,top)=match phase{192=>(0,38.,false),193=>(1,90.,false),_=>(0,38.,true)};
                                        assert_eq!(index,Some(expected));
                                        let size=w.viewport_size();
                                        let position=gpui::point(size.width-gpui::px(x),if top{gpui::px(29.)}else{size.height-gpui::px(32.)});
                                        w.on_next_frame(move|w,cx|live_click(position,false,w,cx));
                                        ""
                                    }
                                    195=>{
                                        assert!(index.is_none());
                                        assert!(s.preview());
                                        s.change_setting(super::settings::Setting::Theme,w,cx).unwrap();
                                        s.change_setting(super::settings::Setting::Slides,w,cx).unwrap();
                                        assert!(s.commands("Начать презентацию").is_empty());
                                        assert!(!s.v.workspace().unwrap().slides);
                                        assert_eq!(fs::read_to_string(lab.path().join("W05/Показ.md")).unwrap(),content);
                                        assert_eq!(fs::read(lab.path().join("W05/образец.svg")).unwrap(),fs::read(originals.join("образец.svg")).unwrap());
                                        phase=if cfg!(windows){196}else{205};return false
                                    }
                                    _=>unreachable!()
                                };
                                if !send.is_empty(){w.on_next_frame(move|w,cx|key(send,w,cx));}
                                phase+=1;cx.notify();return false
                            }
                            #[cfg(windows)]
                            if (196..=204).contains(&phase){
                                use super::web::Op;
                                match phase{
                                    196=>{
                                        server=web_sample();
                                        let source=format!("[Демо]({server}/jump)");
                                        std::sync::Arc::make_mut(&mut s.v).create("Сайт.md",&source).unwrap();
                                        s.edit_note("Сайт.md".into(),w,cx);
                                        s.action(Cmd::Read,w,cx);
                                        let vault::Inline::Link{from,target}=&s.page[0].spans[0].1 else{panic!("link missing")};
                                        assert_eq!(target,&format!("{server}/jump"));
                                        s.action(Cmd::Link(from.clone(),target.clone()),w,cx);
                                        assert_eq!(s.web.active,Some(0),"{}",s.status);
                                    }
                                    197=>{
                                        let p=&s.web.items[0];
                                        if !p.loaded {
                                            assert!(matches!(p.message.as_str(),"Открытие…"|"Загрузка…"),"{}",p.message);
                                            return false;
                                        }
                                        assert!(p.visible());
                                        assert!(p.blocked>0);
                                        assert_eq!(p.url,format!("{server}/demo"));
                                        assert_eq!(p.title,"Демо");
                                        s.action(Cmd::WebOp(Op::Reader),w,cx);
                                    }
                                    198=>{
                                        let page=&s.web.items[0];
                                        let Some(text)=&page.text else{assert!(page.message.is_empty(),"{}",page.message);return false};
                                        assert!(!page.visible());
                                        assert!(text.contains("Маяк") && !text.contains("Шапка"),"{text}");
                                        s.action(Cmd::WebOp(Op::Save(page.reader_target())),w,cx);
                                        assert!(s.web.active.is_none(),"{}",s.status);
                                        let saved=s.v.read("Демо.md").unwrap().text;
                                        assert!(saved.contains("Маяк") && saved.contains(&format!("{server}/demo")));
                                        assert_eq!(s.v.read("Сайт.md").unwrap().text,format!("[Демо]({server}/jump)"));
                                        s.action(Cmd::TabNumber(9),w,cx);
                                        assert_eq!(s.web.active,Some(0));
                                        s.action(Cmd::WebOp(Op::Reader),w,cx);
                                        s.action(Cmd::Web,w,cx);
                                    }
                                    199=>{
                                        let p=s.picker.as_ref().unwrap();
                                        p.input.update(cx,|q,cx|q.set_value("file:///C:/test.md",w,cx));
                                        w.on_next_frame(move|w,cx|key("enter",w,cx));
                                    }
                                    200=>{
                                        let p=s.picker.as_ref().unwrap();
                                        assert!(!p.error.is_empty());
                                        assert_eq!(s.web.items.len(),1);
                                        p.input.update(cx,|q,cx|q.set_value(format!("{server}/second"),w,cx));
                                        w.on_next_frame(move|w,cx|key("enter",w,cx));
                                    }
                                    201=>{
                                        assert_eq!(s.web.active,Some(1),"{}",s.status);
                                        let p=&s.web.items[1];
                                        if !p.loaded{assert!(matches!(p.message.as_str(),"Открытие…"|"Загрузка…"),"{}",p.message);return false}
                                        assert_eq!(p.title,"Вторая");
                                        s.action(Cmd::Cycle(false),w,cx);
                                        assert_eq!(s.web.active,Some(0));
                                        s.action(Cmd::Close,w,cx);
                                        assert_eq!(s.web.items.len(),1);
                                        s.action(Cmd::Close,w,cx);
                                        assert!(s.web.items.is_empty());
                                        let canvas=format!(r#"{{"nodes":[{{"id":"w","type":"link","url":"{server}/demo","x":0,"y":0,"width":200,"height":120}}],"edges":[]}}"#);
                                        fs::write(lab.path().join("W05/Сеть.canvas"),canvas).unwrap();
                                        if let Some(v)=s.v.rescan(&[]).unwrap(){s.v=v.into()}
                                        s.show_board("Сеть.canvas".into(),w,cx);
                                    }
                                    202=>{
                                        let view=s.board.as_ref().unwrap();
                                        let pos=view.bounds.get().origin+view.screen(&view.data.nodes[0]).center();
                                        s.board_hit(pos,w,cx);
                                        assert_eq!(s.web.active,Some(0));
                                    }
                                    203=>{
                                        let p=&s.web.items[0];
                                        if !p.loaded{assert!(matches!(p.message.as_str(),"Открытие…"|"Загрузка…"),"{}",p.message);return false}
                                        assert_eq!(p.title,"Демо");
                                        s.open_web(&format!("{server}/attachment"),w,cx);
                                    }
                                    204=>{
                                        if s.web.items[1].blocked==0{return false}
                                        assert_eq!(s.web.items[1].url,format!("{server}/attachment"));
                                        s.change_setting(super::settings::Setting::Web,w,cx).unwrap();
                                        assert!(s.web.items.is_empty());
                                        assert!(s.commands("Открыть веб-страницу").is_empty());
                                        s.action(Cmd::Link("Сайт.md".into(),format!("{server}/demo")),w,cx);
                                        assert!(s.web.items.is_empty());
                                        phase=205;return false
                                    }
                                    _=>unreachable!()
                                }
                                phase+=1;cx.notify();return false
                            }
                            if (205..=215).contains(&phase){
                                use super::settings::Setting;
                                let base=lab.path().join("W05");
                                let clips=||fs::read_dir(&base).unwrap().filter_map(|e|e.ok()?.file_name().into_string().ok().filter(|n|n.ends_with(".wav"))).collect::<Vec<_>>();
                                let revised="---\nid: 007\n---\nОбновлено";
                                let send=match phase{
                                    205=>{
                                        let v=std::sync::Arc::make_mut(&mut s.v);
                                        v.create("Запуск.md","Начало").unwrap();
                                        v.create("Интервью.md","Исходник").unwrap();
                                        s.edit_note("Запуск.md".into(),w,cx);
                                        s.action(Cmd::StartRecording,w,cx);
                                        assert!(s.status.contains("Нет доступа к микрофону"),"{}",s.status);
                                        assert!(!s.audio.busy());
                                        assert!(clips().is_empty());
                                        s.audio.allow=true;
                                        s.action(Cmd::StartRecording,w,cx);
                                        assert!(s.audio.busy());
                                        let capture = s.audio.capture_stamp();
                                        assert!(s.enabled(&Cmd::PauseRecording(true)));
                                        s.action(Cmd::PauseRecording(true),w,cx);
                                        assert!(capture.upgrade().is_none());
                                        assert_eq!(s.audio.recording_info(true)["phase"], "paused");
                                        assert!(!s.enabled(&Cmd::PauseRecording(true)));
                                        assert!(s.enabled(&Cmd::PauseRecording(false)));
                                        s.action(Cmd::PauseRecording(false),w,cx);
                                        assert_eq!(s.audio.recording_info(true)["phase"], "recording");
                                        assert!(clips().is_empty());
                                        assert!(s.change_setting(Setting::Recorder,w,cx).is_err());
                                        s.action(Cmd::Folder,w,cx);
                                        assert!(s.status.contains("перед выходом"));
                                        s.action(Cmd::CancelRecording,w,cx);
                                        assert!(!s.audio.busy());
                                        assert!(clips().is_empty());
                                        "ctrl-p"
                                    }
                                    206=>{
                                        let p=s.picker.as_ref().unwrap();
                                        p.input.update(cx,|q,cx|q.set_value("Диктофон · Начать запись",w,cx));
                                        "enter"
                                    }
                                    207=>{
                                        assert!(s.audio.busy(),"{}",s.status);
                                        assert!(!s.enabled(&Cmd::StartRecording));
                                        let original = s.recording_intent(&Cmd::StopRecording,None).unwrap();
                                        s.edit_note("Интервью.md".into(),w,cx);
                                        assert!(!original.current(s));
                                        assert_eq!(s.audio.recording_label(s.recording_tab(None),vault::UiLanguage::Ru).1,"Остановить и вставить сюда");
                                        ""
                                    }
                                    208=>{
                                        fs::write(base.join("Интервью.md"),revised).unwrap();
                                        s.action(Cmd::StopRecording,w,cx);
                                        assert!(s.audio.busy(),"{}",s.status);
                                        assert!(clips().is_empty());
                                        assert!(s.sync(w,cx));
                                        assert_eq!(s.tabs[s.active].n.text,revised);
                                        s.action(Cmd::StopRecording,w,cx);
                                        assert!(s.audio.saving);
                                        s.edit_note("Запуск.md".into(),w,cx);
                                        phase=215;return false
                                    }
                                    215=>{
                                        if s.audio.saving{return false}
                                        assert!(s.audio.busy());
                                        assert!(clips().is_empty());
                                        s.edit_note("Интервью.md".into(),w,cx);
                                        phase=208;
                                        "ctrl-p"
                                    }
                                    209=>{
                                        let p=s.picker.as_ref().unwrap();
                                        p.input.update(cx,|q,cx|q.set_value("Диктофон · Остановить и вставить запись",w,cx));
                                        "enter"
                                    }
                                    210=>{
                                        if s.audio.saving{return false}
                                        assert!(!s.audio.busy(),"{}",s.status);
                                        let files=clips();
                                        assert_eq!(files.len(),1,"{}",s.status);
                                        assert_eq!(s.v.playback(&files[0]).unwrap().frames,16000);
                                        assert_eq!(fs::read_to_string(base.join("Запуск.md")).unwrap(),"Начало");
                                        assert_eq!(fs::read_to_string(base.join("Интервью.md")).unwrap(),format!("{revised}\n\n![[{}]]\n",files[0]));
                                        "ctrl-z"
                                    }
                                    211=>{
                                        assert!(s.sync(w,cx));
                                        assert_eq!(fs::read_to_string(base.join("Интервью.md")).unwrap(),revised);
                                        assert_eq!(clips().len(),1);
                                        "ctrl-y"
                                    }
                                    212=>{
                                        assert!(s.sync(w,cx));
                                        s.action(Cmd::Read,w,cx);
                                        ""
                                    }
                                    213=>{
                                        let vault::Inline::Link{from,target}=&s.page.iter().find(|r|r.text.starts_with('▶')).unwrap().spans[0].1 else{panic!("missing sound")};
                                        s.action(Cmd::Link(from.clone(),target.clone()),w,cx);
                                        assert!(s.audio.playing(),"{}",s.status);
                                        s.action(Cmd::StopPlayback,w,cx);
                                        assert!(!s.audio.playing());
                                        s.change_setting(Setting::Recorder,w,cx).unwrap();
                                        ""
                                    }
                                    214=>{
                                        assert!(!s.v.workspace().unwrap().recorder);
                                        assert!(s.commands("Диктофон").is_empty());
                                        s.action(Cmd::StartRecording,w,cx);
                                        assert!(!s.audio.busy());
                                        assert_eq!(clips().len(),1);
                                        phase=216;return false
                                    }
                                    _=>unreachable!()
                                };
                                if !send.is_empty(){w.on_next_frame(move|w,cx|key(send,w,cx));}
                                phase+=1;cx.notify();return false
                            }
                            if (216..=222).contains(&phase){
                                let out=lab.path().join("site.html");
                                let send=match phase{
                                    216=>{
                                        let v=std::sync::Arc::make_mut(&mut s.v);
                                        v.create("Site.md","---\npublish: true\n---\n# Public\n[[Hidden]]").unwrap();
                                        v.create("Hidden.md","---\npublish: false\n---\nSECRET").unwrap();
                                        "ctrl-p"
                                    }
                                    217=>{
                                        let p=s.picker.as_ref().unwrap();
                                        p.input.update(cx,|q,cx|q.set_value("Опубликовать изменения",w,cx));
                                        "enter"
                                    }
                                    218=>{
                                        let p=s.publish.as_ref().expect("publication");
                                        if p.busy{return false}
                                        let rows=p.plan.as_ref().unwrap().rows();
                                        assert!(rows.contains(&("Site.md","Новый",Some(true))));
                                        assert!(rows.contains(&("Hidden.md","publish: false",None)));
                                        s.review_publish(cx);
                                        ""
                                    }
                                    219=>{
                                        let p=s.publish.as_ref().unwrap();
                                        if p.busy{return false}
                                        assert!(p.edition.as_ref().expect(&p.error).preview.contains("Public"));
                                        s.save_publish(&out,w,cx);
                                        let html=fs::read_to_string(&out).unwrap();
                                        assert!(html.contains("Public")&&!html.contains("SECRET")&&!html.contains("Hidden"));
                                        assert!(s.publish.is_none());
                                        ""
                                    }
                                    220=>{s.action(Cmd::Publish,w,cx);""}
                                    221=>{
                                        let p=s.publish.as_ref().unwrap();
                                        if p.busy{return false}
                                        assert!(p.plan.as_ref().unwrap().rows().contains(&("Site.md","Без изменений",Some(true))));
                                        "escape"
                                    }
                                    222=>{
                                        assert!(s.publish.is_none());
                                        s.change_setting(super::settings::Setting::Publish,w,cx).unwrap();
                                        assert!(s.commands("Опубликовать изменения").is_empty());
                                        phase=223;return false
                                    }
                                    _=>unreachable!()
                                };
                                if !send.is_empty(){w.on_next_frame(move|w,cx|key(send,w,cx));}
                                phase+=1;cx.notify();return false
                            }
                            if (223..=234).contains(&phase){
                                let peer=lab.path().join("Другой");
                                let local=lab.path().join("W05");
                                let send=match phase{
                                    223=>{
                                        fs::create_dir(&peer).unwrap();
                                        fs::write(peer.join("Site.md"),"Другая версия").unwrap();
                                        fs::write(peer.join("Вход.md"),"Вход").unwrap();
                                        "ctrl-p"
                                    }
                                    224=>{
                                        let p=s.picker.as_ref().unwrap();
                                        p.input.update(cx,|q,cx|q.set_value("Синхронизация · Сравнить",w,cx));
                                        "enter"
                                    }
                                    225=>{
                                        assert!(s.pairing.is_some());
                                        s.scan_pair(peer,cx);
                                        ""
                                    }
                                    226=>{
                                        let p=s.pairing.as_ref().unwrap();
                                        if p.busy{return false}
                                        let plan=p.plan.as_ref().expect(&p.message);
                                        let i=plan.rows().iter().position(|r|r.path()=="Site.md"&&r.conflict()).unwrap();
                                        assert_eq!(plan.rows()[i].source(),None);
                                        s.compare_pair(i,cx);
                                        ""
                                    }
                                    227=>{
                                        let p=s.pairing.as_ref().unwrap();
                                        if p.busy{return false}
                                        let (_,values)=p.detail.as_ref().expect(&p.message);
                                        assert!(values[0].as_ref().unwrap().contains("Public"));
                                        assert_eq!(values[1].as_deref(),Some("Другая версия"));
                                        "escape"
                                    }
                                    228=>{
                                        let p=s.pairing.as_mut().unwrap();
                                        assert!(p.detail.is_none());
                                        let plan=p.plan.as_mut().unwrap();
                                        for i in 0..plan.rows().len(){
                                            match plan.rows()[i].path(){
                                                "Site.md"=>plan.keep_both(i).unwrap(),
                                                "Вход.md"=>assert_eq!(plan.rows()[i].source(),Some(1)),
                                                _=>plan.choose(i,None),
                                            }
                                        }
                                        s.confirm_pair(w,cx);
                                        ""
                                    }
                                    229=>{
                                        assert!(s.pairing.as_ref().unwrap().review);
                                        assert!(!local.join("Вход.md").exists());
                                        assert_eq!(fs::read_to_string(peer.join("Site.md")).unwrap(),"Другая версия");
                                        "escape"
                                    }
                                    230=>{
                                        assert!(!s.pairing.as_ref().unwrap().review);
                                        assert!(!local.join("Вход.md").exists());
                                        s.confirm_pair(w,cx);
                                        ""
                                    }
                                    231=>{s.confirm_pair(w,cx);""}
                                    232=>{
                                        let p=s.pairing.as_ref().unwrap();
                                        if p.busy{return false}
                                        assert!(p.message.starts_with("Готово"),"{}",p.message);
                                        for root in [&local,&peer]{
                                            assert_eq!(fs::read_to_string(root.join("Вход.md")).unwrap(),"Вход");
                                            assert_eq!(fs::read_to_string(root.join("Site (конфликт).md")).unwrap(),"Другая версия");
                                            assert!(fs::read_to_string(root.join("Site.md")).unwrap().contains("Public"));
                                        }
                                        assert!(!peer.join("Hidden.md").exists());
                                        s.scan_pair(peer,cx);
                                        ""
                                    }
                                    233=>{
                                        let p=s.pairing.as_ref().unwrap();
                                        if p.busy{return false}
                                        assert_eq!(p.plan.as_ref().unwrap().equal(),3);
                                        "escape"
                                    }
                                    234=>{
                                        assert!(s.pairing.is_none());
                                        s.change_setting(super::settings::Setting::Pair,w,cx).unwrap();
                                        assert!(!s.v.workspace().unwrap().pairing);
                                        assert!(s.commands("Синхронизация · Сравнить").is_empty());
                                        phase=235;return false
                                    }
                                    _=>unreachable!()
                                };
                                if !send.is_empty(){w.on_next_frame(move|w,cx|key(send,w,cx));}
                                phase+=1;cx.notify();return false
                            }
                            if (235..=237).contains(&phase){
                                let path=lab.path().join("W05").join("Неоткрытая.md");
                                match phase{
                                    235=>{
                                        fs::write(&path,"ИндексА").unwrap();
                                        if let Some(v)=s.v.rescan(&[]).unwrap(){s.v=v.into()}
                                        s.left=true;
                                        s.bookmarks=false;
                                        s.offset=0;
                                        for term in ["ИндексА","ИндексБ"]{
                                            s.q.update(cx,|q,cx|q.set_value(term,w,cx));
                                            s.term=term.into();
                                            s.refresh(cx);
                                        }
                                    }
                                    236=>{
                                        let Some(result)=&s.results else{return false};
                                        assert_eq!(s.term,"ИндексБ");
                                        assert_eq!(result.files,0);
                                        fs::write(&path,"ИндексБ").unwrap();
                                    }
                                    237=>{
                                        let Some(result)=&s.results else{return false};
                                        if result.files==0{return false}
                                        assert_eq!(result.groups[0].path,"Неоткрытая.md");
                                        assert!(s.partial_results.is_none());
                                        phase=251;return false
                                    }
                                    _=>unreachable!()
                                }
                                phase+=1;return false
                            }
                            if (251..=255).contains(&phase){
                                match phase{
                                    251=>{
                                        s.edit_note("Site.md".into(),w,cx);
                                        s.focus_document(w,cx);
                                        let e=&s.tabs[s.active].e;
                                        let start=e.read(cx).value().find("Public").unwrap();
                                        e.update(cx,|e,cx|e.set_selected_range(start..start+6,cx));
                                        w.on_next_frame(move|w,cx|key("ctrl-shift-f",w,cx));
                                    }
                                    252=>{
                                        assert_eq!(s.q.read(cx).value().as_ref(),"Public");
                                        assert!(s.q.read(cx).focus_handle(cx).is_focused(w));
                                        s.q.update(cx,|q,cx|q.set_value("Public (",w,cx));
                                    }
                                    253=>{
                                        if s.term!="Public ("||s.results.is_none(){return false}
                                        assert!(s.results.as_ref().unwrap().error.is_some());
                                        assert!(s.paths.is_empty());
                                        s.q.update(cx,|q,cx|q.set_value(r#"file:Site.md ("Public" OR /missing/) -архив"#,w,cx));
                                    }
                                    254=>{
                                        if !s.term.starts_with("file:Site")||s.results.is_none(){return false}
                                        let result=s.results.as_ref().unwrap();
                                        assert_eq!(result.error,None);
                                        assert_eq!(result.files,1);
                                        assert_eq!(result.groups[0].path,"Site.md");
                                        assert_eq!(result.groups[0].lines[0].matched,"Public");
                                        w.on_next_frame(move|w,cx|key("enter",w,cx));
                                    }
                                    255=>{
                                        assert_eq!(s.tabs[s.active].n.path,"Site.md");
                                        assert!(!s.q.read(cx).focus_handle(cx).is_focused(w));
                                        phase=268;return false
                                    }
                                    _=>unreachable!()
                                }
                                phase+=1;return false
                            }
                            if (268..=275).contains(&phase){
                                use crate::search_panel::{Action::*,Menu};
                                let run=|s:&mut Desk,a,w:&mut Window,cx:&mut gpui::Context<Desk>|s.action(Cmd::SearchPanel(a),w,cx);
                                match phase{
                                    268=>{
                                        assert_eq!(s.workspace.search.recent[0],s.term);
                                        assert!(!s.workspace.search.recent.iter().any(|q|q=="Public ("));
                                        run(s,Toggle(Menu::Options),w,cx);
                                    }
                                    269=>{
                                        run(s,Explain,w,cx);
                                        run(s,Collapse,w,cx);
                                        run(s,Toggle(Menu::Sort),w,cx);
                                    }
                                    270=>run(s,Order(vault::SearchOrder::ModifiedNewest),w,cx),
                                    271=>{
                                        if s.results.is_none(){return false}
                                        run(s,More,w,cx);
                                    }
                                    272=>{
                                        let Some(result)=&s.results else{return false};
                                        assert_eq!(result.copy_text(true).as_deref(),Some("- [[Site]]"));
                                        assert!(result.explanation.contains("или"));
                                        let p=s.v.workspace().unwrap().search;
                                        assert!(p.collapsed&&p.extended&&p.explain);
                                        assert_eq!(p.order,vault::SearchOrder::ModifiedNewest);
                                        run(s,Toggle(Menu::Copy),w,cx);
                                    }
                                    273=>s.action(Cmd::Clear,w,cx),
                                    274=>{
                                        assert!(s.term.is_empty());
                                        assert!(s.q.read(cx).focus_handle(cx).is_focused(w));
                                        let query=s.workspace.search.recent[0].clone();
                                        run(s,Recent(query),w,cx);
                                    }
                                    275=>{
                                        if !s.term.starts_with("file:Site")||s.results.is_none(){return false}
                                        assert_eq!(s.paths.as_slice(),["Site.md"]);
                                        run(s,Forget,w,cx);
                                        run(s,History,w,cx);
                                        assert!(s.v.workspace().unwrap().search.history_off);
                                        run(s,History,w,cx);
                                        run(s,Collapse,w,cx);
                                        run(s,Explain,w,cx);
                                        run(s,More,w,cx);
                                        run(s,Order(vault::SearchOrder::Relevance),w,cx);
                                        assert_eq!(s.v.workspace().unwrap().search,vault::SearchPreferences::default());
                                        phase=276;return false
                                    }
                                    _=>unreachable!()
                                }
                                phase+=1;return false
                            }
                            if (276..=283).contains(&phase){
                                let root=lab.path().join("W05");
                                let body="\u{feff}# Проверка\r\n```query\r\nfile:BlockTest Маячок\r\n```\r\n~~~query\r\n(\r\n~~~\r\n";
                                match phase{
                                    276=>{
                                        s.action(Cmd::Clear,w,cx);
                                        fs::write(root.join("Queries.md"),body).unwrap();
                                        for i in 0..11{fs::write(root.join(format!("BlockTest{i:02}.md")),"# Заголовок\nМаячок").unwrap()}
                                        s.v=s.v.rescan(&[]).unwrap().unwrap().into();
                                        s.edit_note("Queries.md".into(),w,cx);
                                        s.action(Cmd::Read,w,cx);
                                        s.start_queries(crate::PaneTarget::Active,cx);
                                        let pending=s.embeds.blocks.token();
                                        s.edit_note("Site.md".into(),w,cx);
                                        assert!(pending.upgrade().is_none());
                                    }
                                    277=>{
                                        assert!(s.embeds.blocks.result(0).is_none());
                                        s.edit_note("Queries.md".into(),w,cx);
                                        s.action(Cmd::Read,w,cx);
                                    }
                                    278=>{
                                        let Some(bad)=s.embeds.blocks.result(1) else{return false};
                                        assert!(bad.error.is_some());
                                        let first=s.embeds.blocks.result(0).unwrap();
                                        assert_eq!((first.files,first.groups.len()),(11,10));
                                        assert_eq!(first.groups[0].path,"BlockTest00.md");
                                        s.embeds.blocks.page(0,10);
                                    }
                                    279=>{
                                        let Some(next)=s.embeds.blocks.result(0) else{return false};
                                        assert_eq!(next.groups.len(),1);
                                        assert_eq!(next.groups[0].path,"BlockTest10.md");
                                        fs::write(root.join("BlockTest10.md"),"Уже нет").unwrap();
                                    }
                                    280=>{
                                        let Some(next)=s.embeds.blocks.result(0) else{return false};
                                        if next.files==11{return false}
                                        assert_eq!(next.files,10);
                                        let g=&next.groups[0];
                                        let row=g.lines[0].row;
                                        assert_eq!(row,1);
                                        s.follow_query(crate::PaneTarget::Active,g.path.clone(),Some(row),w,cx);
                                    }
                                    281=>{
                                        assert_eq!(s.tabs[s.active].n.path,"BlockTest00.md");
                                        assert!(s.workspace.search.recent.is_empty());
                                        assert_eq!(fs::read(root.join("Queries.md")).unwrap(),body.as_bytes());
                                        assert!(s.apply_exclusions("/[/".into(),cx).is_err());
                                        s.apply_exclusions("BlockTest00.md; /BlockTest0[12]/".into(),cx).unwrap();
                                        s.edit_note("Queries.md".into(),w,cx);
                                        s.action(Cmd::Read,w,cx);
                                    }
                                    282=>{
                                        let Some(result)=s.embeds.blocks.result(0) else{return false};
                                        assert_eq!(result.files,7);
                                        assert_eq!(result.groups[0].path,"BlockTest03.md");
                                        s.apply_exclusions(String::new(),cx).unwrap();
                                        s.start_queries(crate::PaneTarget::Active,cx);
                                        let token=s.embeds.blocks.token();
                                        let old=s.v.clone();
                                        s.v=vault::Vault::open(lab.path()).unwrap().into();
                                        s.start_queries(crate::PaneTarget::Active,cx);
                                        assert!(token.upgrade().is_none());
                                        s.v=old;
                                        s.edit_note("Site.md".into(),w,cx);
                                    }
                                    283=>{
                                        assert!(s.embeds.blocks.result(0).is_none());
                                        assert!(s.term.is_empty());
                                        phase=284;return false
                                    }
                                    _=>unreachable!()
                                }
                                phase+=1;cx.notify();return false
                            }
                            if (284..=293).contains(&phase){
                                use crate::backlinks::Op;
                                let root=lab.path().join("W05");
                                let raw="\u{feff}---\r\nvalue: 007\r\n---\r\n[[Лоцман]]\r\nФонарь и Фонарь\r\n";
                                match phase{
                                    284=>{
                                        if !property_scroll::advance(&mut property_scroll_step,&root,s,w,cx){return false}
                                        fs::write(root.join("Лоцман.md"),"---\naliases: [Фонарь]\ndone: false\n---\n# Цель").unwrap();
                                        fs::write(root.join("Откуда.md"),raw).unwrap();
                                        fs::write(root.join("Без связей.md"),"Лоцман").unwrap();
                                        s.v=s.v.rescan(&[]).unwrap().unwrap().into();
                                        s.edit_note("Откуда.md".into(),w,cx);
                                        s.edit_note("Лоцман.md".into(),w,cx);
                                        s.action(Cmd::Backlinks,w,cx);
                                    }
                                    285=>{
                                        if empty_group_step < 13 {
                                            assert!(waiting<24,"group step {empty_group_step} timed out");
                                            empty_groups::advance(&mut empty_group_step,s,w,cx);
                                            return false
                                        }
                                        assert!(s.workspace.live);
                                        let state=s.tabs[s.active].e.read(cx);
                                        let src="---\naliases: [Фонарь]\ndone: false\n---\n# Цель";
                                        let body=src.find('#').unwrap();
                                        if !matches!(properties_step, 10 | 15) {
                                            assert_eq!(state.value().as_ref(),src);
                                        }
                                        let map=state.display_map();
                                        if properties_step==1 && form_check<6 {
                                            match form_check {
                                                0=>{
                                                    assert!(s.right);
                                                    s.action(Cmd::ToggleRight,w,cx);
                                                    TREE_POINTS.with_borrow_mut(|p|p.remove(&80106));
                                                }
                                                1|3=>{
                                                    let id=if form_check==1{80106}else{80107};
                                                    let Some(point)=TREE_POINTS.with_borrow(|p|p.get(&id).copied()) else{return false};
                                                    assert!(!s.right && map.is_buffer_line_hidden(1));
                                                    w.on_next_frame(move|w,cx|live_click(point,false,w,cx));
                                                }
                                                2=>{
                                                    let picker=s.picker.as_ref().expect("inline add");
                                                    assert!(matches!(&picker.mode,super::picker::Mode::Property(edit) if edit.extra.is_some()));
                                                    assert!(!s.right);
                                                    s.dismiss_picker(w,cx);
                                                    TREE_POINTS.with_borrow_mut(|p|p.remove(&80107));
                                                }
                                                4=>{
                                                    assert!(!s.right && !map.is_buffer_line_hidden(1));
                                                    assert_eq!(state.selected_range(),0..0);
                                                    assert_eq!(s.tabs[s.active].live.1.property_rows.get(),0);
                                                    s.action(Cmd::ToggleRight,w,cx);
                                                    s.action(Cmd::Jump(4),w,cx);
                                                }
                                                5=>{
                                                    assert!(s.right);
                                                    s.tabs[s.active].e.update(cx,|e,cx|assert!(e.set_folded(0,true,cx)));
                                                    properties_step=0;
                                                    eprintln!("Inline add and source action with hidden right sidebar OK");
                                                }
                                                _=>unreachable!()
                                            }
                                            form_check+=1;cx.notify();return false;
                                        }
                                        if properties_step<3{
                                            if !map.is_fold_candidate(0){return false}
                                            assert_eq!(state.selected_range(),body..body);
                                            assert!(map.is_buffer_line_hidden(1));
                                            assert!(!map.is_buffer_line_hidden(4));
                                            let title=state.range_to_bounds(&(1..3)).unwrap();
                                            assert!(title.size.width>gpui::px(45.),"properties label {title:?}");
                                            if properties_step==0 {
                                                if s.tabs[s.active].live.1.property_rows.get()==0{return false}
                                                properties_step=1;
                                                cx.notify();
                                                return false
                                            }
                                            assert_eq!(s.tabs[s.active].live.1.property_rows.get()>0,properties_step==1);
                                            let point=if properties_step==1{state.range_to_bounds(&(0..1)).unwrap().center()}else{title.center()};
                                            TREE_POINTS.with_borrow_mut(|p|p.remove(&80108));
                                            w.on_next_frame(move|w,cx|live_click(point,false,w,cx));
                                            properties_step+=1;return false
                                        }
                                        if (3..=16).contains(&properties_step) {
                                            let file=root.join("Лоцман.md");
                                            match properties_step {
                                                3|5|8|14=>{
                                                    let id=match properties_step {5=>80112,14=>80110,_=>80108};
                                                    let Some(point)=TREE_POINTS.with_borrow(|p|p.get(&id).copied()) else{return false};
                                                    assert!(map.is_buffer_line_hidden(1));
                                                    assert!(point.y<state.row_bounds(4).unwrap().top());
                                                    TREE_POINTS.with_borrow_mut(|p|p.remove(&80109));
                                                    w.on_next_frame(move|w,cx|live_click(point,false,w,cx));
                                                }
                                                4|6|9=>{
                                                    let picker=s.inline_field(cx).expect("inline value");
                                                    assert!(picker.input.read(cx).focus_handle(cx).is_focused(w));
                                                    let Some(point)=TREE_POINTS.with_borrow(|p|p.get(&80109).copied()) else{return false};
                                                    assert!(point.y<state.row_bounds(4).unwrap().top());
                                                    if properties_step==6{
                                                        assert!(picker.input.read(cx).value().is_empty());
                                                        let more=TREE_POINTS.with_borrow(|p|p[&80111]);
                                                        w.on_next_frame(move|w,cx|live_click(more,false,w,cx));
                                                    }else{
                                                        assert_eq!(picker.input.read(cx).value().as_ref(),"Фонарь");
                                                        assert_eq!(picker.input.read(cx).selected_range(),0.."Фонарь".len());
                                                        picker.input.update(cx,|q,cx|q.set_value("Путеводный огонь",w,cx));
                                                        let k=if properties_step==4{"escape"}else{"enter"};
                                                        w.on_next_frame(move|w,cx|key(k,w,cx));
                                                    }
                                                }
                                                7=>{
                                                    assert!(s.inline_field(cx).is_none() && s.picker.is_some());
                                                    w.on_next_frame(move|w,cx|key("escape",w,cx));
                                                }
                                                10=>{
                                                    assert!(s.picker.is_none());
                                                    let saved=fs::read_to_string(&file).unwrap();
                                                    assert!(saved.contains("Путеводный огонь"),"{saved}");
                                                    let at=saved.find('#').unwrap();
                                                    assert_eq!(state.selected_range(),at..at);
                                                    w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
                                                }
                                                11=>{
                                                    assert!(s.sync(w,cx));
                                                    assert_eq!(fs::read(&file).unwrap(),src.as_bytes());
                                                    s.action(Cmd::Jump(4),w,cx);
                                                }
                                                12=>{
                                                    if !map.is_fold_candidate(0){return false}
                                                    s.tabs[s.active].e.update(cx,|e,cx|{e.set_folded(0,true,cx);});
                                                }
                                                13=>{
                                                    TREE_POINTS.with_borrow_mut(|p|p.remove(&80110));
                                                    if s.tabs[s.active].live.1.property_rows.get()==0 {
                                                        let point=state.range_to_bounds(&(1..3)).unwrap().center();
                                                        w.on_next_frame(move|w,cx|live_click(point,false,w,cx));
                                                    }
                                                    cx.notify();
                                                }
                                                15=>{
                                                    assert!(s.picker.is_none());
                                                    assert_eq!(fs::read_to_string(&file).unwrap(),src.replace("done: false","done: true"));
                                                    w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
                                                }
                                                16=>{
                                                    assert!(s.sync(w,cx));
                                                    assert_eq!(fs::read(&file).unwrap(),src.as_bytes());
                                                    eprintln!("Inline field Escape, append, expanded editor, Enter and checkbox undo OK");
                                                    s.action(Cmd::Jump(1),w,cx);
                                                }
                                                _=>unreachable!()
                                            }
                                            properties_step+=1;
                                            return false
                                        }
                                        assert_eq!(s.tabs[s.active].live.1.property_rows.get(),0);
                                        eprintln!("Inline property click, edit, body caret and byte-exact undo OK");
                                        assert!(!map.is_buffer_line_hidden(1));
                                        assert_eq!(state.selected_range(),4..4);
                                        assert_eq!(fs::read(root.join("Лоцман.md")).unwrap(),src.as_bytes());
                                        eprintln!("Live properties fold, expand, collapse, jump and original bytes OK");
                                        let panel=s.backlinks.as_ref().unwrap();
                                        let Some(result)=&panel.result else{return false};
                                        let r=result.as_ref().unwrap();
                                        assert_eq!((r.linked.len(),r.plain.len()),(1,2));
                                        assert_eq!(r.linked[0].hits[0].row,3);
                                        s.action(Cmd::PinLinks,w,cx);
                                        s.action(Cmd::Open("Откуда.md".into()),w,cx);
                                        s.action(Cmd::NewTab,w,cx);
                                        assert!(s.empty_index().is_some() && s.enabled(&Cmd::PinLinks));
                                        assert_eq!(s.link_tab().unwrap().n.path,"Лоцман.md");
                                        assert_eq!(s.tabs[s.active].n.path,"Откуда.md");
                                        s.action(Cmd::Mention(Op::Context),w,cx);
                                        s.action(Cmd::Mention(Op::Collapse),w,cx);
                                        s.action(Cmd::Mention(Op::Section(1)),w,cx);
                                        s.action(Cmd::Mention(Op::Sort),w,cx);
                                    }
                                    286=>{
                                        s.action(Cmd::Mention(Op::Order(vault::SearchOrder::NameDescending)),w,cx);
                                        s.action(Cmd::Mention(Op::Section(1)),w,cx);
                                        s.action(Cmd::Mention(Op::Collapse),w,cx);
                                        s.action(Cmd::Mention(Op::Filter),w,cx);
                                        s.backlinks.as_ref().unwrap().filter.update(cx,|q,cx|q.set_value("(",w,cx));
                                    }
                                    287=>{
                                        let p=s.backlinks.as_ref().unwrap();
                                        if !matches!(p.result,Some(Err(_))){return false}
                                        p.filter.update(cx,|q,cx|q.set_value("file:Откуда",w,cx));
                                    }
                                    288=>{
                                        let p=s.backlinks.as_ref().unwrap();
                                        let Some(Ok(r))=&p.result else{return false};
                                        assert_eq!(r.plain.len(),1);
                                        assert_eq!(r.plain[0].count,2);
                                        assert_eq!(r.plain[0].hits[1].row,4);
                                        s.action(Cmd::Mention(Op::Link(0,1,std::sync::Arc::new(()))),w,cx);
                                        assert_eq!(fs::read(root.join("Откуда.md")).unwrap(),raw.as_bytes());
                                        let stamp=s.backlinks.as_ref().unwrap().stamp.clone();
                                        s.action(Cmd::Mention(Op::Link(0,1,stamp)),w,cx);
                                        assert_eq!(s.status,"Упоминание связано");
                                        assert!(s.empty_index().is_some());
                                    }
                                    289=>{
                                        let p=s.backlinks.as_ref().unwrap();
                                        let Some(Ok(r))=&p.result else{return false};
                                        assert_eq!((r.linked[0].count,r.plain[0].count),(2,1));
                                        let expected=raw.replace("и Фонарь","и [[Лоцман|Фонарь]]");
                                        assert_eq!(fs::read(root.join("Откуда.md")).unwrap(),expected.as_bytes());
                                        let tab=s.tabs.iter().find(|t|t.n.path=="Откуда.md").unwrap();
                                        assert!(tab.e.read(cx).value().contains("и [[Лоцман|Фонарь]]"));
                                        let stale=s.backlinks.as_ref().unwrap().stamp.clone();
                                        s.action(Cmd::PinLinks,w,cx);
                                        assert!(s.link_tab().is_none() && !s.enabled(&Cmd::PinLinks));
                                        s.action(Cmd::Mention(Op::Link(0,0,stale)),w,cx);
                                        assert_eq!(fs::read(root.join("Откуда.md")).unwrap(),expected.as_bytes());
                                        s.action(Cmd::Close,w,cx);
                                        eprintln!("Pinned mentions: filter, checked conversion, unpin and stale action OK");
                                        s.action(Cmd::Open("Откуда.md".into()),w,cx);
                                    }
                                    290=>{
                                        let p=s.backlinks.as_ref().unwrap();
                                        let Some(Ok(r))=&p.result else{return false};
                                        assert!(r.linked.is_empty()&&r.plain.is_empty());
                                        s.action(Cmd::Open("Лоцман.md".into()),w,cx);
                                        s.action(Cmd::Mention(Op::Filter),w,cx);
                                        s.apply_exclusions("Без связей.md".into(),cx).unwrap();
                                    }
                                    291=>{
                                        let p=s.backlinks.as_ref().unwrap();
                                        let Some(Ok(r))=&p.result else{return false};
                                        assert_eq!(r.plain.len(),1);
                                        assert_eq!(r.plain[0].path,"Откуда.md");
                                        assert!(r.plain[0].hits[0].can_link());
                                        fs::write(root.join("Откуда.md"),"Другая версия").unwrap();
                                        let stamp=p.stamp.clone();
                                        s.action(Cmd::Mention(Op::Link(0,0,stamp)),w,cx);
                                        assert!(s.status.contains("Конфликт"),"{}",s.status);
                                    }
                                    292=>{
                                        let p=s.backlinks.as_ref().unwrap();
                                        let Some(Ok(r))=&p.result else{return false};
                                        assert!(r.linked.is_empty()&&r.plain.is_empty());
                                        assert_eq!(fs::read_to_string(root.join("Откуда.md")).unwrap(),"Другая версия");
                                        s.apply_exclusions(String::new(),cx).unwrap();
                                        s.action(Cmd::Backlinks,w,cx);
                                        s.edit_note("Site.md".into(),w,cx);
                                    }
                                    293=>{
                                        assert!(s.backlinks.is_none());
                                        phase=294;return false
                                    }
                                    _=>unreachable!()
                                }
                                phase+=1;cx.notify();return false
                            }
                            if (294..=311).contains(&phase){
                                let root=lab.path().join("W05");
                                let body="# Остров\nЗдесь ^shore\n🧭 ";
                                let name="Подсказки.md";
                                let e=s.tabs[s.active].e.clone();
                                let mut send="";
                                match phase{
                                    294=>{
                                        std::sync::Arc::make_mut(&mut s.v).create(name,body).unwrap();
                                        s.edit_note(name.into(),w,cx);
                                        s.focus_document(w,cx);
                                    }
                                    295=>{
                                        e.update(cx,|ed,cx|{
                                            ed.set_selected_range(body.len()..body.len(),cx);
                                            ed.replace_text_in_range(None,"[[Фонар",w,cx)
                                        });
                                    }
                                    296=>{
                                        let p=s.wiki.popup.as_ref().expect("alias suggestions");
                                        if p.pending{return false}
                                        assert!(e.read(cx).focus_handle(cx).is_focused(w));
                                        assert_eq!(p.list.choices[0].link,"Лоцман|Фонарь");
                                        send="enter"
                                    }
                                    297=>{
                                        let expected=format!("{body}[[Лоцман|Фонарь]]");
                                        assert_eq!(e.read(cx).value().as_ref(),expected);
                                        assert_eq!(e.read(cx).selected_range(),expected.len()..expected.len());
                                        assert!(s.wiki.popup.is_none());
                                        send="ctrl-z"
                                    }
                                    298=>{
                                        assert_eq!(e.read(cx).value().as_ref(),format!("{body}[[Фонар"));
                                        send="ctrl-y"
                                    }
                                    299=>{
                                        let expected=format!("{body}[[Лоцман|Фонарь]]");
                                        assert_eq!(e.read(cx).value().as_ref(),expected);
                                        e.update(cx,|ed,cx|ed.replace_text_in_range(None," [[#ост",w,cx));
                                    }
                                    300=>{
                                        let p=s.wiki.popup.as_ref().expect("heading suggestions");
                                        if p.pending{return false}
                                        assert_eq!(p.list.choices[0].link,"#Остров");
                                        send="tab"
                                    }
                                    301=>{
                                        assert!(e.read(cx).value().ends_with("[[#Остров]]"));
                                        e.update(cx,|ed,cx|ed.replace_text_in_range(None," [[#^sho",w,cx));
                                    }
                                    302=>{
                                        let p=s.wiki.popup.as_ref().expect("block suggestions");
                                        if p.pending{return false}
                                        assert_eq!(p.list.choices[0].link,"#^shore");
                                        send="enter"
                                    }
                                    303=>{
                                        assert!(e.read(cx).value().ends_with("[[#^shore]]"));
                                        e.update(cx,|ed,cx|ed.replace_text_in_range(None," [[BlockTest",w,cx));
                                    }
                                    304=>{
                                        let p=s.wiki.popup.as_ref().expect("file suggestions");
                                        if p.pending{return false}
                                        assert_eq!(p.list.choices.len(),11);
                                        send="down"
                                    }
                                    305=>{
                                        assert_eq!(s.wiki.popup.as_ref().unwrap().selected,1);
                                        send="escape"
                                    }
                                    306=>{
                                        assert!(s.wiki.popup.is_none());
                                        assert!(e.read(cx).value().ends_with(" [[BlockTest"));
                                        e.update(cx,|ed,cx|ed.replace_and_mark_text_in_range(None,"中",None,w,cx));
                                    }
                                    307=>{
                                        assert!(e.read(cx).is_composing());
                                        assert!(s.wiki.popup.is_none());
                                        e.update(cx,|ed,cx|ed.replace_text_in_range(None,"00",w,cx));
                                    }
                                    308=>{
                                        let p=s.wiki.popup.as_ref().expect("after composition");
                                        if p.pending{return false}
                                        assert_eq!(p.list.choices[0].path,"BlockTest00.md");
                                        let token=p.token();
                                        assert!(s.sync(w,cx));
                                        s.edit_note("Site.md".into(),w,cx);
                                        s.accept_wiki(0,&token,w,cx);
                                        assert!(e.read(cx).value().ends_with(" [[BlockTest00"));
                                    }
                                    309=>{
                                        assert!(s.wiki.popup.is_none());
                                        let saved=fs::read_to_string(root.join(name)).unwrap();
                                        assert_eq!(saved,format!("{body}[[Лоцман|Фонарь]] [[#Остров]] [[#^shore]] [[BlockTest00"));
                                        let end=e.read(cx).value().len();
                                        e.update(cx,|ed,cx|ed.set_selected_range(end..end,cx));
                                        send="enter"
                                    }
                                    310=>{
                                        assert!(e.read(cx).value().ends_with("[[Hidden]]\n"));
                                        send="ctrl-z"
                                    }
                                    311=>{
                                        assert!(e.read(cx).value().ends_with("[[Hidden]]"));
                                        phase=312;return false
                                    }
                                    _=>unreachable!()
                                }
                                if !send.is_empty(){w.on_next_frame(move|w,cx|key(send,w,cx));}
                                phase+=1;cx.notify();return false
                            }
                            if (312..=321).contains(&phase){
                                use super::settings::Setting;
                                let root=lab.path().join("W05");
                                let from="Записи/Форматы.md";
                                let dest="Карты/Север (1).md";
                                let target="---\naliases: [Фарватер]\n---\n# Ближний рейд\nМаяк на берегу\n# Дальний рейд\nКонец";
                                let raw="../Карты/Север%20%281%29.md#Ближний%20рейд";
                                let e=s.tabs[s.active].e.clone();
                                match phase{
                                    312=>{
                                        fs::create_dir_all(root.join("Записи")).unwrap();
                                        fs::create_dir_all(root.join("Карты")).unwrap();
                                        fs::write(root.join(dest),target).unwrap();
                                        fs::write(root.join(from),"\u{feff}---\r\nid: 007\r\n---\r\n").unwrap();
                                        s.v=s.v.rescan(&[]).unwrap().unwrap().into();
                                        s.edit_note(from.into(),w,cx);
                                        s.focus_document(w,cx);
                                        assert_eq!(s.workspace.links,vault::LinkFormat::default());
                                        s.change_setting(Setting::Wikilinks,w,cx).unwrap();
                                        s.change_setting(Setting::LinkPath,w,cx).unwrap();
                                        assert_eq!(s.v.workspace().unwrap().links,vault::LinkFormat{markdown:true,path:vault::LinkPath::Relative});
                                    }
                                    313=>{
                                        e.update(cx,|ed,cx|{
                                            let end=ed.value().len();
                                            ed.set_selected_range(end..end,cx);
                                            ed.replace_text_in_range(None,"![[Север (1)#ближ",w,cx)
                                        });
                                    }
                                    314|317|319=>{
                                        let p=s.wiki.popup.as_ref().expect("link format");
                                        if p.pending{return false}
                                        assert_eq!(p.list.choices[0].path,dest);
                                        w.on_next_frame(move|w,cx|key("enter",w,cx));
                                    }
                                    315=>{
                                        assert!(e.read(cx).value().ends_with(&format!("![Север (1)#Ближний рейд]({raw})")));
                                        s.action(Cmd::Read,w,cx);
                                        assert!(s.page.iter().any(|r|r.depth==1&&r.text.contains("Маяк на берегу")));
                                        assert!(!s.page.iter().any(|r|r.text.contains("Дальний рейд")));
                                    }
                                    316=>{
                                        s.action(Cmd::Read,w,cx);
                                        s.change_setting(Setting::LinkPath,w,cx).unwrap();
                                        assert_eq!(s.workspace.links.path,vault::LinkPath::Vault);
                                        e.update(cx,|ed,cx|ed.replace_text_in_range(None,"\n[[Фарват",w,cx));
                                    }
                                    318=>{
                                        assert!(e.read(cx).value().ends_with("[Фарватер](Карты/Север%20%281%29.md)"));
                                        s.change_setting(Setting::Wikilinks,w,cx).unwrap();
                                        e.update(cx,|ed,cx|ed.replace_text_in_range(None,"\n[[Фарват",w,cx));
                                    }
                                    320=>{
                                        assert!(e.read(cx).value().ends_with("[[Карты/Север (1)|Фарватер]]"));
                                        assert!(s.sync(w,cx));
                                        s.change_setting(Setting::LinkPath,w,cx).unwrap();
                                        assert_eq!(s.v.workspace().unwrap().links,vault::LinkFormat::default());
                                        let bytes=fs::read(root.join(from)).unwrap();
                                        assert!(bytes.starts_with("\u{feff}---\r\nid: 007\r\n---\r\n".as_bytes()));
                                        assert_eq!(s.v.read(from).unwrap().links.len(),3);
                                        s.action(Cmd::Link(from.into(),raw.into()),w,cx);
                                    }
                                    321=>{
                                        assert_eq!(s.tabs[s.active].n.path,dest);
                                        assert_eq!(fs::read(root.join(dest)).unwrap(),target.as_bytes());
                                        phase=322;return false
                                    }
                                    _=>unreachable!()
                                }
                                phase+=1;cx.notify();return false
                            }
                            if (322..=334).contains(&phase){
 let root=lab.path().join("W05");
 let dest="AnchorTarget.md";
 let from="AnchorSource.md";
 let initial="\u{feff}---\r\nid: 007\r\n---\r\nExternal block\r\n";
 let e=s.tabs[s.active].e.clone();
 let mut send="";
 match phase{
 322=>{
 fs::write(root.join(dest),initial).unwrap();
 fs::write(root.join(from),"🙂 Local block\n\n").unwrap();
 s.v=s.v.rescan(&[]).unwrap().unwrap().into();
 s.edit_note(dest.into(),w,cx);
 s.edit_note(from.into(),w,cx);s.focus_document(w,cx);
 }
 323|329=>{e.update(cx,|ed,cx|{
 let end=ed.value().len();ed.set_selected_range(end..end,cx);
 ed.replace_text_in_range(None,if phase==323{"[[AnchorTarget#^external"}else{"\n\n[[#^local"},w,cx)
 });}
 324|330=>{
 let p=s.wiki.popup.as_ref().expect("block suggestions");
 if p.pending{return false}
 assert!(p.list.choices[0].needs_id());
 send="enter"
 }
 325|327=>{
 let a=s.v.read(from).unwrap();
 let b=s.v.read(dest).unwrap();
 assert_eq!(e.read(cx).value().as_ref(),a.text.as_str());
 assert!(b.text.contains("External block ^"));
 assert_eq!(s.tabs.iter().find(|t|t.n.path==dest).unwrap().e.read(cx).value().as_ref(),b.text.as_str());
 assert_eq!(vault::fragment_row(&b.text,&a.links[0]),Some(3));
 if phase==325{send="ctrl-z"}
 }
 326=>{
 assert!(e.read(cx).value().ends_with("#^external"));
 assert_eq!(fs::read(root.join(dest)).unwrap(),initial.as_bytes());
 send="ctrl-y"
 }
 328=>assert!(s.sync(w,cx)),
 331|333=>{
 assert!(e.read(cx).value().contains("Local block ^"));
 assert!(e.read(cx).value().ends_with("]]"));
 if phase==331{send="ctrl-z"}
 }
 332=>{
 assert!(e.read(cx).value().ends_with("[[#^local"));
 assert!(!e.read(cx).value().contains("Local block ^"));
 send="ctrl-y"
 }
 334=>{
 assert!(s.sync(w,cx));
 phase=335;return false
 }
 _=>unreachable!()
 }
 if !send.is_empty(){w.on_next_frame(move|w,cx|key(send,w,cx));}
 phase+=1;cx.notify();return false
 }
 if (335..=342).contains(&phase){
 if s.pending_hit.is_some(){return false}
 use gpui::px;
 let root=lab.path().join("W05");
 let board="SearchCanvas.canvas";
 let data=r#"{"nodes":[{"id":"far","x":0,"y":0,"width":200,"height":120,"type":"text","text":"Слева"},{"id":"port","x":8000,"y":1600,"width":200,"height":120,"type":"text","text":"ПортоваяКарточка"}],"edges":[{"id":"ferry","fromNode":"far","toNode":"port","label":"ПаромнаяПереправа"}]}"#;
 let updated=data.replace("ПортоваяКарточка","БалтийскаяПристань");
 let term=match phase{335=>"БалтийскаяПристань",338=>"ПаромнаяПереправа",340=>"file:ScanSearch",_=>""};
 match phase{
 335=>{
 fs::write(root.join(board),data).unwrap();
 fs::write(root.join("ScanSearch.pdf"),[255,0,254]).unwrap();
 s.v=s.v.rescan(&[]).unwrap().unwrap().into();
 s.left=true;s.bookmarks=false;s.offset=0;
 }
 336=>{
 let Some(result)=&s.results else{return false};
 assert_eq!(result.files,0);
 fs::write(root.join(board),&updated).unwrap();
 }
 337|339=>{
 let changed=if phase==337 {updated.replace("БалтийскаяПристань","Не та карточка")}else{updated.replace("ПаромнаяПереправа","Не та связь")};
 if stale_canvas.is_none(){
 let Some(result)=&s.results else{return false};
 if result.files==0{return false}
 assert_eq!(result.files,1);
 let g=&result.groups[0];assert_eq!(g.path,board);
 let hit=g.lines[0].clone();
 let path=g.path.clone();
 let before=s.board_states();
 fs::write(root.join(board),&changed).unwrap();
 s.open_canvas_match(path.clone(),&hit,None,w,cx);
 assert!(s.pending_hit.is_some());
 stale_canvas=Some((path,hit,before));
 return false
 }
 let (path,hit,before)=stale_canvas.take().unwrap();
 assert!(s.status.contains("повторите поиск"),"{}",s.status);
 assert_eq!(s.board_states(),before);
 assert_eq!(fs::read(root.join(board)).unwrap(),changed.as_bytes());
 eprintln!("Stale Canvas hit rejected before navigation, phase {phase}");
 let moved=if phase==337 {updated.replace("8000","9100")}else{updated.clone()};
 fs::write(root.join(board),moved).unwrap();
 s.open_canvas_match(path,&hit,None,w,cx)
 }
 338|340=>{
 let v=s.board.as_ref().unwrap();
 if phase==338{
 assert_eq!(v.marked,Some(vault::CanvasMatch::Node("port".into())));
 assert_eq!(v.data.nodes[v.data.index["port"]].x,9100);
 let center=v.screen(&v.data.nodes[v.data.index["port"]]).center();
 let size=v.bounds.get().size;
 assert!(size.width>px(100.));
 assert!(f32::from(center.x-size.width*0.5).abs()<2.);
 assert!(f32::from(center.y-size.height*0.5-px(24.)).abs()<2.);
 }else{
 assert_eq!(v.marked,Some(vault::CanvasMatch::Edge("ferry".into())));
 s.close_board(w,cx);
 }
 }
 341=>{
 let Some(result)=&s.results else{return false};
 assert_eq!(result.paths,["ScanSearch.pdf"]);
 assert!(result.groups[0].lines.is_empty());
 assert_eq!(fs::read(root.join(board)).unwrap(),updated.as_bytes());
 assert_eq!(fs::read(root.join("ScanSearch.pdf")).unwrap(),[255,0,254]);
 s.action(Cmd::Clear,w,cx)
 }
 342=>{phase=343;return false}
 _=>unreachable!()
 }
 if !term.is_empty(){
 s.q.update(cx,|q,cx|q.set_value(term,w,cx));
 s.term=term.into();s.refresh(cx);
 }
 phase+=1;cx.notify();return false
 }
 if (343..=363).contains(&phase){
 let codecs=std::env::var("CK_AUDIO_CODECS").as_deref()==Ok("1");
 let song=if codecs{"MediaCheck/Tone.flac"}else{"MediaCheck/Sound #1.WAV"};
 let canvas="MediaTest.canvas";
 let root=lab.path().join("W05");
 let pic="MediaCheck/Map #1.SVG";
 let audio="MediaCheck/Sound #1.WAV";
 let svg=r#"<svg xmlns="http://www.w3.org/2000/svg" width="60" height="30"><rect width="60" height="30"/></svg>"#;
 let sample=||{
 let mut data=b"RIFF".to_vec();
 data.extend_from_slice(&128036u32.to_le_bytes());
 data.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
 data.extend_from_slice(&8000u32.to_le_bytes());
 data.extend_from_slice(&16000u32.to_le_bytes());
 data.extend_from_slice(b"\x02\0\x10\0data");
 data.extend_from_slice(&128000u32.to_le_bytes());
 data.resize(128044,0);data
 };
 let term=match phase{343=>"path:MediaCheck file:Map",346=>"path:MediaCheck file:Sound",_=>""};
 match phase{
 343=>{
 fs::create_dir(root.join("MediaCheck")).unwrap();
 fs::write(root.join(pic),svg).unwrap();fs::write(root.join("Map #1.SVG"),"invalid").unwrap();
 fs::write(root.join(audio),sample()).unwrap();fs::write(root.join("Sound #1.WAV"),"invalid").unwrap();
 if codecs{
 let mut encoder=std::process::Command::new("ffmpeg");
 #[cfg(windows)] {use std::os::windows::process::CommandExt;encoder.creation_flags(0x08000000);}
 assert!(encoder.args(["-nostdin","-loglevel","error","-f","lavfi","-i","sine=frequency=440:sample_rate=44100:duration=8","-c:a","flac"]).arg(root.join(song)).status().unwrap().success());
 }
 fs::write(root.join(canvas),serde_json::json!({"nodes":[{"id":"sound","type":"file","file":song,"x":0,"y":0,"width":200,"height":120}],"edges":[]}).to_string()).unwrap();
 s.v=s.v.rescan(&[]).unwrap().unwrap().into();
 }
 344|347=>{
 let Some(result)=&s.results else{return false};
 let path=if phase==344{pic}else{audio};
 assert_eq!(result.paths,[path]);
 s.action(Cmd::Open(result.groups[0].path.clone()),w,cx);
 if phase==347{
 AUDIO_TRACK.with(|p|p.set(None));
 s.action(Cmd::PausePlayback,w,cx);
 assert!(s.audio.loading());
 }
 }
 345=>{
 assert_eq!(s.zoom.as_deref(),Some(pic));
 let Some((x,y))=s.pictures.dimensions(pic) else{return false};
 assert!(x>0&&x==y*2);
 w.on_next_frame(move|w,cx|key("escape",w,cx));
 }
 346=>assert!(s.zoom.is_none()),
 348=>{
 if s.audio.loading(){return false}
 let (file,paused,pos)=s.audio.transport().unwrap_or_else(||panic!("{}",s.status));assert_eq!(file,audio);assert!(paused&&pos==0);
 let point=AUDIO_TRACK.with(|p|p.get().unwrap());
 w.on_next_frame(move|w,cx|live_click(point,false,w,cx));
 }
 349=>{
 if s.audio.loading(){return false}
 let (_,paused,pos)=s.audio.transport().unwrap();assert!(paused);assert!(pos.abs_diff(32000)<512,"seek {pos}");
 s.action(Cmd::PausePlayback,w,cx);
 }
 350=>{
 let (_,paused,pos)=s.audio.transport().unwrap();assert!(!paused);assert!(pos>32000);
 s.action(Cmd::Open(audio.into()),w,cx);
 assert!(!s.audio.playing());
 s.follow_query(crate::PaneTarget::Active,audio.into(),None,w,cx);
 assert!(s.audio.playing());
 s.action(Cmd::StopPlayback,w,cx);
 }
 351=>{
 s.follow_query(crate::PaneTarget::Active,pic.into(),None,w,cx);
 assert_eq!(s.zoom.as_deref(),Some(pic));s.show_picture(None,w,cx);
 s.action(Cmd::Link("Site.md".into(),"MediaCheck/Sound%20%231.WAV".into()),w,cx);
 assert!(s.audio.loading());
 s.action(Cmd::StopPlayback,w,cx);
 s.action(Cmd::Clear,w,cx);
 }
 352=>{
 assert!(!s.audio.playing());
 assert_eq!(fs::read(root.join(audio)).unwrap(),sample());
 assert_eq!(fs::read(root.join(pic)).unwrap(),svg.as_bytes());
 }
 353=>{s.show_board(canvas.into(),w,cx)}
 354=>{
 let view=s.board.as_ref().unwrap();
 let pos=view.bounds.get().origin+view.screen(&view.data.nodes[0]).center();
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 355=>{
 if s.audio.loading(){return false}
 assert_eq!(s.audio.transport().unwrap_or_else(||panic!("canvas {}",s.status)).0,song);
 s.action(Cmd::PausePlayback,w,cx);
 s.action(Cmd::SeekPlayback(if codecs{88200}else{16000}),w,cx);
 }
 356=>{
 if s.audio.loading(){return false}
 assert_eq!(s.audio.transport().unwrap(),(song.into(),true,if codecs{88200}else{16000}));
 s.action(Cmd::StopPlayback,w,cx);
 s.close_board(w,cx);
 s.restore_graph(vault::GraphState{groups:Default::default(),panel_open:None,tab_pinned:false,follow_note:false,follow_editor:None,highlight:Default::default(),
 active:true,options:vault::graph::Options{attachments:true,query:"MediaCheck/Map".into(),..Default::default()},colors:String::new(),sections:[false;4],zoom:1.,pan:[0.;2],arrows:false,radius:1.,thickness:1.,fade:0.
 },w,cx);
 }
 357=>{
 let Some(pos)=s.graph.as_ref().unwrap().media_point(pic) else{return false};
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 358=>{
 assert_eq!(s.zoom.as_deref(),Some(pic));
 s.show_picture(None,w,cx);
 s.graph=None;
 s.action(Cmd::Open(audio.into()),w,cx);
 s.action(Cmd::PausePlayback,w,cx);
 }
 359=>{
 if s.audio.loading(){return false}
 assert!(s.audio.transport().unwrap().1);
 fs::rename(root.join(audio),root.join("Original.wav")).unwrap();
 let mut changed=sample();changed[46]=7;
 fs::write(root.join(audio),changed).unwrap();
 s.action(Cmd::SeekPlayback(400),w,cx);
 }
 360=>{
 if s.audio.loading(){return false}
 assert!(!s.audio.playing());
 assert!(s.status.contains("изменился"),"{}",s.status);
 assert_eq!(fs::read(root.join(audio)).unwrap()[46],7);
 assert_eq!(fs::read(root.join("Original.wav")).unwrap(),sample());
 s.action(Cmd::Open(pic.into()),w,cx);
 s.show_picture(None,w,cx);
 s.action(Cmd::Open(audio.into()),w,cx);
 s.action(Cmd::Open(song.into()),w,cx);
 }
 361=>{
 if s.audio.loading(){return false}
 if codecs{assert_eq!(s.audio.transport().unwrap().0,song);s.action(Cmd::StopPlayback,w,cx)}
 assert!(!s.audio.playing());
 }
 362=>{s.action(Cmd::Open(song.into()),w,cx);s.action(Cmd::StopPlayback,w,cx)}
 363=>{assert!(!s.audio.playing());s.edit_note("Site.md".into(),w,cx);phase=if cfg!(windows){364}else if timings{238}else{470};return false}
 _=>unreachable!()
 }
 if !term.is_empty(){
 s.q.update(cx,|q,cx|q.set_value(term,w,cx));s.term=term.into();s.refresh(cx);
 }
 phase+=1;cx.notify();return false
 }
 #[cfg(windows)]
 if (364..=465).contains(&phase){
 let auto="Три версии.md";
 let auto_copy="Три версии — копия 1.md";
 let build=|prefix:&str,tail:&str|(0..95).map(|i|format!("{prefix} {i}\n")).collect::<String>()+"🧭\n"+tail;
 let point=|id|MERGE_POINT.with(|p|p.set((id,None)));
 let click_target=||MERGE_POINT.with(|p|p.get().1);
 use super::conflict::Action as Resolve;
 let src="Сборка.md";
 let dest="Сборка — копия 1.md";
 let initial="\u{feff}---\r\nid: 007\r\n---\r\nA\r\n🧭\r\nB\r\n";
 let local="---\nid: 007\n---\nA\n🧭\nЯ\n";
 let disk="---\nid: 007\n---\nДиск\n🧭\nB\n";
 let mixed="---\nid: 007\n---\nДиск\n🧭\nЯ\n";
 let broken="Сбой.md";
 let root=lab.path().join("W05");
 let doc="Листы PDF.pdf";
 let long="Книга.pdf";
 let first="Версии.md";
 let other="Второй конфликт.md";
 let base="\u{feff}---\r\ntags: [проект]\r\n---\r\nПервая версия\r\n";
 let external="Со стороны диска\n";
 let latest="Снова изменено\n";
 let note="PDF-Test.md";
 let text="![[Листы PDF.pdf#page=2&height=240]]\n\n[[Листы PDF.pdf#page=1]]";
 let mut send="";
 match phase{
 364=>{
 PDF_POINT.with(|p|p.set(None));
 fs::write(root.join(doc),super::pdf::sample()).unwrap();
 fs::write(root.join("Второй.pdf"),super::pdf::sample()).unwrap();
 fs::write(root.join(long),super::pdf::sample_pages(0,80)).unwrap();
 fs::write(root.join(note),text).unwrap();
 s.v=s.v.rescan(&[]).unwrap().unwrap().into();
 s.edit_note(note.into(),w,cx);
 s.action(Cmd::Read,w,cx);
 }
 365=>{
 assert!(s.preview());
 let Some(info)=s.pdf.dimensions(doc,2) else{return false};
 assert_eq!(info,(1024,2048,2));
 let Some(pos)=PDF_POINT.with(|p|p.get()) else{return false};
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 366=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,2);
 send="left"
 }
 367=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,1);
 let Some(info)=s.pdf.dimensions(doc,1) else{return false};
 assert_eq!(info,(2048,1024,2));
 send="right"
 }
 368=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,2);
 send="escape"
 }
 369=>{
 assert!(s.pdf.active.is_none());
 assert!(s.preview());
 s.action(Cmd::Link(note.into(),"Листы%20PDF.pdf#page=2".into()),w,cx)
 }
 370=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,2);
 s.pdf_key("escape",w,cx);
 s.action(Cmd::Read,w,cx);
 s.q.update(cx,|q,cx|q.set_value("file:Листы",w,cx));s.term="file:Листы".into();s.offset=0;s.refresh(cx);
 }
 371=>{
 let Some(result)=&s.results else{return false};
 assert_eq!(result.paths,[doc]);
 s.action(Cmd::Open(result.paths[0].clone()),w,cx)
 }
 372=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,1);
 if s.pdf.dimensions(doc,1).is_none(){return false}
 send="end"
 }
 373=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,2);
 if s.pdf.dimensions(doc,2).is_none(){return false}
 s.pdf_key("+",w,cx);s.pdf_key("1",w,cx);send="enter"
 }
 374=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,1);
 if s.pdf.dimensions(doc,1).is_none(){return false}
 s.pdf_key("0",w,cx);
 assert_eq!(fs::read(root.join(doc)).unwrap(),super::pdf::sample());
 fs::write(root.join(doc),b"%PDF-1.4\nbroken").unwrap();
 }
 375=>{
 if !s.pdf.failed(doc){return false}
 assert_eq!(fs::read(root.join(doc)).unwrap(),b"%PDF-1.4\nbroken");
 fs::write(root.join(doc),super::pdf::sample()).unwrap();
 }
 376=>{
 if s.pdf.failed(doc)||s.pdf.dimensions(doc,1).is_none(){return false}
 send="ctrl-w"
 }
 377=>{
 assert!(s.pdf.active.is_none());
 assert_eq!(s.tabs[s.active].n.path,note);
 s.action(Cmd::Clear,w,cx)
 }
 378=>{
 assert_eq!(fs::read(root.join(doc)).unwrap(),super::pdf::sample());
 assert_eq!(fs::read(root.join(note)).unwrap(),text.as_bytes())
 }
 379=>s.action(Cmd::Open(doc.into()),w,cx),
 380=>{
 if s.pdf.dimensions(doc,1).is_none(){return false}
 s.pdf_key("end",w,cx);s.pdf_key("+",w,cx);
 s.action(Cmd::Open("Второй.pdf".into()),w,cx)
 }
 381=>{
 assert_eq!(s.pdf.states().len(),2);
 assert_eq!(s.pdf.active.as_ref().unwrap().page,1);
 send="ctrl-shift-tab"
 }
 382=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().path,doc);
 assert_eq!(s.pdf.active.as_ref().unwrap().page,2);
 assert_eq!(s.pdf.states()[0].zoom,1);
 send="ctrl-tab"
 }
 383=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().path,"Второй.pdf");
 s.action(Cmd::Open(note.into()),w,cx);
 assert!(s.pdf.active.is_none());
 s.action(Cmd::Open(doc.into()),w,cx)
 }
 384=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,2);
 assert_eq!(s.pdf.states().len(),2);
 send="ctrl-w"
 }
 385=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().path,"Второй.pdf");
 send="escape"
 }
 386=>{assert!(s.pdf.tabs.is_empty());s.action(Cmd::Open(doc.into()),w,cx)}
 387=>send="ctrl-f",
 388=>{
 let input=s.pdf.find.as_ref().expect("Ctrl+F PDF").input.clone();
 input.update(cx,|q,cx|q.replace_text_in_range(None,"pDf",w,cx))
 }
 389=>{
 let f=s.pdf.find.as_ref().unwrap();
 if f.pending{return false}
 assert!(f.error.is_none(),"{:?}",f.error);
 assert_eq!(f.hits.len(),2);
 assert_eq!(s.pdf.active.as_ref().unwrap().page,1);
 send="enter"
 }
 390=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,2);
 if s.pdf.dimensions(doc,2).is_none(){return false}
 assert_eq!(s.pdf_copy("copy-text").unwrap(),"PDF");
 assert!(s.pdf_copy("quote").unwrap().contains("#page=2"));
 send="shift-enter"
 }
 391=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,1);
 if s.pdf.dimensions(doc,1).is_none(){return false}
 let f=s.pdf.find.as_ref().unwrap();
 let start=f.test_position(0);
 let position=f.test_position(4);
 w.on_next_frame(move|w,cx|{
 use gpui::{MouseButton,MouseDownEvent,MouseMoveEvent,MouseUpEvent,PlatformInput};
 let button=MouseButton::Left;
 w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:start,pressed_button:None,modifiers:Default::default()}),cx);
 w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position:start,click_count:1,modifiers:Default::default(),first_mouse:false}),cx);
 w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:Some(button),modifiers:Default::default()}),cx);
 w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position,click_count:1,modifiers:Default::default()}),cx);
 })
 }
 392=>{
 assert_eq!(s.pdf_copy("copy-text").unwrap(),"First");
 let quote=s.pdf_copy("quote").unwrap();
 assert_eq!(quote,"> First [[Листы PDF.pdf#page=1&selection=0,0,0,5|Листы PDF, стр. 1]]");
 send="escape"
 }
 393=>{
 assert!(s.pdf.find.is_none());assert!(s.pdf.active.is_some());
 pdf_size=Some(w.viewport_size());
 w.resize(gpui::size(gpui::px(660.),gpui::px(530.)));
 s.pdf_key("+",w,cx);s.pdf_key("+",w,cx);
 send="ctrl-f"
 }
 394=>{
 assert_ne!(w.display(cx).unwrap().id(),cx.primary_display().unwrap().id());
 let input=s.pdf.find.as_ref().unwrap().input.clone();
 input.update(cx,|q,cx|q.replace_text_in_range(None,"Edge",w,cx))
 }
 395=>{
 let f=s.pdf.find.as_ref().unwrap();
 if f.pending{return false}
 assert_eq!(f.hits.len(),2);
 let size=s.pdf.scroll.bounds().size;
 assert!(size.width<=gpui::px(660.) && size.height>=gpui::px(120.),"{size:?}");
 f.assert_visible(0,&s.pdf.scroll);
 send="enter"
 }
 396=>{
 s.pdf.find.as_ref().unwrap().assert_visible(1,&s.pdf.scroll);
 assert!(s.pdf.scroll.offset().x<gpui::px(-800.) && s.pdf.scroll.offset().y<gpui::px(-200.));
 s.pdf_key("+",w,cx)
 }
 397=>{
 s.pdf.find.as_ref().unwrap().assert_visible(1,&s.pdf.scroll);
 send="shift-enter"
 }
 398=>{
 s.pdf.find.as_ref().unwrap().assert_visible(0,&s.pdf.scroll);
 s.pdf.scroll.set_offset(gpui::point(gpui::px(-315.),gpui::px(-249.)));
 }
 399=>{
 assert_eq!(s.pdf.states()[0].scroll,[315,249]);
 s.action(Cmd::Open(note.into()),w,cx)
 }
 400=>{assert!(s.pdf.active.is_none());s.action(Cmd::Open(doc.into()),w,cx)}
 401=>{
 if s.pdf.dimensions(doc,1).is_none(){return false}
 assert_eq!(s.pdf.states()[0].scroll,[315,249]);
 s.pdf_key("right",w,cx)
 }
 402=>{
 assert_eq!(s.pdf.states()[0].scroll,[0,0]);
 assert_eq!(s.pdf.active.as_ref().unwrap().page,2);
 w.resize(pdf_size.take().unwrap())
 }
 403=>{
 assert_ne!(w.display(cx).unwrap().id(),cx.primary_display().unwrap().id());
 PDF_FILTERS.with(|buttons|*buttons.borrow_mut()=[None;5]);
 s.pdf_key("0",w,cx);
 send="ctrl-f"
 }
 404=>{
 let input=s.pdf.find.as_ref().unwrap().input.clone();
 input.update(cx,|q,cx|q.replace_text_in_range(None,"cafe",w,cx))
 }
 405..=410=>{
 let f=s.pdf.find.as_ref().unwrap();
 if f.pending{return false}
 let (hits,marks,button)=match phase{
 405=>(4,4,0),
 406=>(3,3,1),
 407=>(3,3,4),
 408=>(3,1,2),
 409=>(2,1,3),
 _=>(1,1,3),
 };
 assert_eq!(f.hits.len(),hits,"phase {phase}");
 assert_eq!(f.visible_hits(2).count(),marks,"phase {phase}");
 let pos=PDF_FILTERS.with(|buttons|buttons.borrow()[button]).expect("PDF filter");
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 411=>{
 let f=s.pdf.find.as_ref().unwrap();
 if f.pending{return false}
 assert_eq!(f.hits.len(),2);
 s.pdf_key("next-hit",w,cx);
 assert_eq!(s.pdf_copy("copy-text").unwrap(),"café");
 s.pdf_key("close-find",w,cx);
 PDF_THUMB.with(|p|p.set(None));
 }
 412=>{
 let pos=PDF_SIDEBAR.with(|p|p.get().unwrap());
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 413=>{
 if s.pdf.thumb_size(2).is_none(){return false}
 assert_eq!(s.pdf.thumb_size(1),Some((256,128)));
 assert_eq!(s.pdf.thumb_size(2),Some((128,256)));
 assert!(s.pdf_page_link(doc,1).unwrap().contains("#page=1"));
 assert_eq!(s.pdf.active.as_ref().unwrap().page,2);
 let pos=PDF_THUMB.with(|p|p.get().unwrap());
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 414=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,1);
 if s.pdf.dimensions(doc,1).is_none(){return false}
 send="escape"
 }
 415=>{
 assert!(s.pdf.tabs.is_empty());
 s.action(Cmd::Open(long.into()),w,cx)
 }
 416=>{
 if s.pdf.dimensions(long,1).is_none(){return false}
 assert_eq!(s.pdf.dimensions(long,1),Some((2048,1024,80)));
 s.pdf_key("sidebar",w,cx)
 }
 417=>{
 if s.pdf.thumb_size(1).is_none(){return false}
 assert!(s.pdf.thumb_size(80).is_none());
 send="end"
 }
 418=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,80);
 if s.pdf.thumb_size(80).is_none(){return false}
 assert_eq!(s.pdf.thumb_size(80),Some((128,256)));
 assert_eq!(s.pdf.dimensions(long,80),Some((1024,2048,80)));
 assert!(s.pdf.thumb_size(1).is_none());
 assert!(s.pdf.thumb_count()<40);
 send="home"
 }
 419=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,1);
 if s.pdf.thumb_size(1).is_none(){return false}
 assert!(s.pdf.thumb_size(80).is_none());
 let pos=PDF_OUTLINE.with(|p|p.get().unwrap());
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 420=>{
 let state=s.outline_state().expect("outline");
 if state.2=="Загрузка…" || s.pdf.thumb_count()!=0{return false}
 assert_eq!(state,(4,Some(0),""));
 let Some(pos)=PDF_SECTION.with(|p|p.get())else{return false};
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 421=>{
 assert_eq!(s.pdf.active.as_ref().unwrap().page,40);
 if s.pdf.dimensions(long,40).is_none(){return false}
 assert_eq!(s.outline_state(),Some((4,Some(1),"")));
 send="end"
 }
 422=>{
 if s.pdf.dimensions(long,80).is_none(){return false}
 assert_eq!(s.outline_state(),Some((4,Some(3),"")));
 let pos=PDF_OUTLINE.with(|p|p.get().unwrap());
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 423=>{
 assert!(s.outline_state().is_none());
 if s.pdf.thumb_size(80).is_none(){return false}
 send="home"
 }
 424=>{
 if s.pdf.thumb_size(1).is_none(){return false}
 let pos=PDF_SIDEBAR.with(|p|p.get().unwrap());
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 425=>{
 if s.pdf.thumb_count()!=0{return false}
 assert!(s.pdf.dimensions(long,1).is_some());
 send="escape"
 }
 426=>assert_eq!(fs::read(root.join(long)).unwrap(),super::pdf::sample_pages(0,80)),
 427=>{s.action(Cmd::Open(doc.into()),w,cx);s.pdf_key("sidebar",w,cx)}
 428=>{
 if s.outline_state().is_none(){
 let pos=PDF_OUTLINE.with(|p|p.get().unwrap());
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 return false
 }
 if s.outline_state().unwrap().2=="Загрузка…"{return false}
 assert_eq!(s.outline_state(),Some((0,None,"В документе нет оглавления")));
 send="escape"
 }
 429=>{
 assert!(s.pdf.tabs.is_empty());
 assert_eq!(fs::read(root.join(doc)).unwrap(),super::pdf::sample());
 for path in [first,other]{fs::write(root.join(path),base).unwrap()}
 s.v=s.v.rescan(&[]).unwrap().unwrap().into();
 CONFLICT_POINT.with(|p|p.set(None));
 for path in [first,other]{
 s.open(path.into(),w,cx);
 if path==first{
 assert!(s.split.is_none());
 s.split_group(false,w,cx);
 s.split.as_mut().unwrap().state.ratio=615;
 s.tabs[s.active].pinned=true;
 }
 let e=s.tabs[s.active].e.clone();
 e.update(cx,|ed,cx|{
 let end=ed.value().len();
 ed.set_selected_range(end..end,cx);
 ed.insert("Локальная правка\n",w,cx);
 if path==first{ed.set_selected_range(0..3,cx);}
 });
 if path==first{
 s.sync_mirror(w,cx);
 s.split.as_ref().unwrap().mirror.update(cx,|ed,cx|ed.set_selected_range(1..2,cx));
 }
 fs::write(root.join(path),external).unwrap();
 }
 assert!(!s.sync(w,cx));
 s.action(Cmd::Open("Site.md".into()),w,cx);
 assert_eq!(s.tabs[s.active].n.path,"Site.md");
 assert_eq!(s.tabs.iter().filter(|t|t.conflict.is_some()).count(),2);
 }
 430=>{
 let Some(pos)=CONFLICT_POINT.with(|p|p.get())else{return false};
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 431=>{
 let review=s.review.as_ref().expect("comparison");
 let Some(data)=&review.data else{return false};
 assert_eq!(data.diff.removed,1);
 assert_eq!(data.diff.added,5);
 assert_eq!(s.tabs.iter().find(|t|t.e.entity_id()==review.id).unwrap().n.path,first);
 assert!(!s.save_session(w,cx));
 s.action(Cmd::Review(super::conflict::Action::Compare(super::conflict::Mode::BaseLocal)),w,cx);
 }
 432=>{
 let Some(data)=&s.review.as_ref().unwrap().data else{return false};
 assert_eq!((data.diff.removed,data.diff.added),(0,1));
 let id=s.tabs.iter().find(|t|t.n.path==other).unwrap().e.entity_id();
 s.action(Cmd::Review(super::conflict::Action::Show(id)),w,cx)
 }
 433=>{
 let review=s.review.as_ref().unwrap();
 if review.data.is_none(){return false}
 assert_eq!(s.tabs.iter().find(|t|t.e.entity_id()==review.id).unwrap().n.path,other);
 send="escape"
 }
 434=>{
 assert!(s.review.is_none());
 assert_eq!(fs::read(root.join(first)).unwrap(),external.as_bytes());
 assert_eq!(fs::read(root.join(other)).unwrap(),external.as_bytes());
 let pos=CONFLICT_POINT.with(|p|p.get().unwrap());
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 435=>{
 if s.review.as_ref().unwrap().data.is_none(){return false}
 fs::write(root.join(first),latest).unwrap();
 s.action(Cmd::KeepBoth,w,cx);
 }
 436=>{
 if !copy_started {
 let Some(data)=&s.review.as_ref().unwrap().data else{return false};
 assert!(s.review.as_ref().unwrap().notice.contains("изменилась"));
 assert!(!root.join("Версии — копия 1.md").exists());
 assert!(data.diff.lines.iter().any(|l|l.text=="Снова изменено"));
 let id=s.review.as_ref().unwrap().id;
 let idx=s.tabs.iter().position(|t|t.e.entity_id()==id).unwrap();
 let mirror=s.split.as_ref().unwrap().mirror.entity_id();
 s.action(Cmd::KeepBoth,w,cx);
 copy_editor=Some((id,idx,mirror));
 copy_started=true;
 return false;
 }
 copy_started=false;
 let (id,idx,mirror)=copy_editor.take().unwrap();
 assert!(s.review.is_none());
 assert_eq!(fs::read(root.join(first)).unwrap(),latest.as_bytes());
 assert_eq!(fs::read(root.join("Версии — копия 1.md")).unwrap(),format!("{base}Локальная правка\r\n").as_bytes());
 assert_eq!(s.tabs.iter().filter(|t|t.conflict.is_some()).count(),1);
 assert_eq!(s.tabs[s.active].n.path,"Site.md");
 let t=&s.tabs[idx];
 assert!(t.pinned);
 assert_eq!(t.e.entity_id(),id);
 assert_eq!(t.e.read(cx).selected_range(),0..3);
 let p=s.split.as_ref().unwrap();
 assert_eq!(p.mirror.entity_id(),mirror);
 assert_eq!(p.mirror.read(cx).selected_range(),1..2);
 assert_eq!(p.state.selected,t.n.path);
 assert_eq!(p.state.other[0].revision,t.n.rev);
 assert_eq!(p.state.ratio,615);
 }
 437=>{
 let pos=CONFLICT_POINT.with(|p|p.get().unwrap());
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 438=>{
 if s.review.as_ref().unwrap().data.is_none(){return false}
 let e=s.tabs.iter().find(|t|t.n.path==other).unwrap().e.clone();
 e.update(cx,|ed,cx|ed.insert("Ещё",w,cx));
 s.action(Cmd::KeepBoth,w,cx);
 assert!(s.review.as_ref().unwrap().notice.contains("изменилась"));
 assert!(!root.join("Второй конфликт — копия 1.md").exists());
 }
 439=>{
 if !copy_started {
 if s.review.as_ref().unwrap().data.is_none(){return false}
 s.action(Cmd::KeepBoth,w,cx);
 copy_started=true;
 return false;
 }
 copy_started=false;
 assert!(s.review.is_none());
 assert_eq!(fs::read(root.join(other)).unwrap(),external.as_bytes());
 assert_eq!(fs::read(root.join("Второй конфликт — копия 1.md")).unwrap(),format!("{base}Локальная правка\r\nЕщё").as_bytes());
 assert!(s.tabs.iter().all(|t|t.conflict.is_none()));
 assert_eq!(s.tabs[s.active].n.path,"Site.md");
 assert!(s.save_session(w,cx));
 let split=s.v.layouts().unwrap().last.unwrap().split.unwrap();
 assert_eq!(split.selected,"Версии — копия 1.md");
 assert!(split.current.contains(&"Второй конфликт — копия 1.md".into()));
 assert_eq!(split.ratio,615);
 s.action(Cmd::MergeGroups,w,cx);
 }
 440=>{
 fs::write(root.join(src),initial).unwrap();
 fs::write(root.join(broken),initial).unwrap();
 s.v=s.v.rescan(&[]).unwrap().unwrap().into();
 s.edit_note(src.into(),w,cx);
 let e=s.tabs[s.active].e.clone();
 e.update(cx,|ed,cx|ed.set_value(local,w,cx));
 fs::write(root.join(src),disk).unwrap();
 assert!(!s.sync(w,cx));
 s.action(Cmd::Review(Resolve::Show(e.entity_id())),w,cx)
 }
 441=>{
 if s.review.as_ref().unwrap().data.is_none(){return false}
 s.action(Cmd::Review(Resolve::Toggle(0)),w,cx);
 s.action(Cmd::Review(Resolve::ResetChoices),w,cx);
 assert_eq!(s.review.as_ref().unwrap().data.as_ref().unwrap().diff.chosen(),0);
 s.action(Cmd::Review(Resolve::ReplayChoice(false)),w,cx);
 assert_eq!(s.review.as_ref().unwrap().data.as_ref().unwrap().diff.chosen(),1);
 s.action(Cmd::Review(Resolve::ReplayChoice(false)),w,cx);
 assert_eq!(s.review.as_ref().unwrap().data.as_ref().unwrap().diff.chosen(),0);
 s.action(Cmd::Review(Resolve::ReplayChoice(true)),w,cx);
 assert_eq!(s.review.as_ref().unwrap().data.as_ref().unwrap().diff.chosen(),1);
 assert_eq!(fs::read(root.join(src)).unwrap(),disk.as_bytes());
 assert!(!root.join(dest).exists());
 s.action(Cmd::Review(Resolve::Preview),w,cx);
 s.action(Cmd::Review(Resolve::Back),w,cx);
 s.action(Cmd::Review(Resolve::Preview),w,cx);
 s.action(Cmd::Review(Resolve::Toggle(0)),w,cx);
 s.action(Cmd::Review(Resolve::Toggle(0)),w,cx);
 s.action(Cmd::Review(Resolve::Preview),w,cx);
 assert!(!root.join(dest).exists());
 }
 442=>{
 let Some(preview)=s.review.as_ref().unwrap().preview.as_deref() else {return false};
 assert_eq!(preview,mixed);
 fs::write(root.join(src),format!("\u{feff}{disk}")).unwrap();
 s.action(Cmd::Review(Resolve::Merge),w,cx);
 }
 443=>{
 let review=s.review.as_ref().unwrap();
 if review.saving { return false; }
 let Some(data)=&review.data else{return false};
 assert!(review.notice.contains("изменилась"),"{}",review.notice);
 assert!(!root.join(dest).exists());
 assert_eq!(data.diff.chosen(),0);
 s.action(Cmd::Review(Resolve::Toggle(0)),w,cx);
 s.action(Cmd::Review(Resolve::Preview),w,cx);
 }
 444=>{
 if let Some(r)=&s.review {
     if r.preview.is_some() {
         assert!(!copy_started,"{}",r.notice);
         s.action(Cmd::Review(Resolve::Merge),w,cx);
         copy_started=true;
     }
     return false;
 }
 copy_started=false;
 assert_eq!(s.tabs[s.active].n.path,dest);
 assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),mixed);
 assert_eq!(fs::read_to_string(root.join(dest)).unwrap(),format!("\u{feff}{}",mixed.replace('\n',"\r\n")));
 let draft=s.v.drafts().unwrap().into_iter().find(|d|d.path==src).unwrap();
 assert_eq!(s.v.snapshot_text(src,&draft).unwrap(),local);
 send="ctrl-z"
 }
 445=>{
 assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),local);
 assert!(s.sync(w,cx));
 assert_eq!(s.v.read(dest).unwrap().text,local);
 send="ctrl-y"
 }
 446=>{
 assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),mixed);
 assert!(s.sync(w,cx));
 assert_eq!(s.v.read(dest).unwrap().text,mixed);
 assert_eq!(fs::read_to_string(root.join(src)).unwrap(),format!("\u{feff}{disk}"));
 s.edit_note(broken.into(),w,cx);
 let e=s.tabs[s.active].e.clone();
 e.update(cx,|ed,cx|ed.set_value(local,w,cx));
 fs::write(root.join(broken),[0xff,0xfe]).unwrap();
 assert!(!s.sync(w,cx));
 s.action(Cmd::Review(Resolve::Show(e.entity_id())),w,cx)
 }
 447=>{
 let Some(data)=&s.review.as_ref().unwrap().data else{return false};
 assert_eq!((data.diff.added,data.diff.removed),(1,1));
 s.action(Cmd::Review(Resolve::Toggle(0)),w,cx);
 s.action(Cmd::Review(Resolve::Preview),w,cx);
 assert!(s.review.as_ref().unwrap().preview.is_none());
 }
 448=>{
 if !copy_started {
 s.action(Cmd::KeepBoth,w,cx);
 copy_started=true;
 return false;
 }
 copy_started=false;
 assert_eq!(s.tabs[s.active].n.path,"Сбой — копия 1.md");
 assert_eq!(s.tabs[s.active].n.text,local);
 assert_eq!(fs::read(root.join(broken)).unwrap(),[0xff,0xfe]);
 }
 449=>{
 fs::write(root.join(auto),build("База","A\nB\n")).unwrap();
 s.v=s.v.rescan(&[]).unwrap().unwrap().into();
 s.edit_note(auto.into(),w,cx);
 let e=s.tabs[s.active].e.clone();
 e.update(cx,|ed,cx|ed.set_value(build("Моя","A\nМоё"),w,cx));
 fs::write(root.join(auto),build("Файл","Их\nB\n")).unwrap();
 assert!(!s.sync(w,cx));
 point(155013);
 s.action(Cmd::Review(Resolve::Show(e.entity_id())),w,cx);
 }
 450=>{
 let Some(pos)=click_target()else{return false};
 point(155021);
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 451=>{
 let Some(data)=&s.review.as_ref().unwrap().data else{return false};
 if data.diff.remaining()!=1{return false}
 assert_eq!(data.diff.chosen(),1);
 assert!(data.diff.pending(0));
 assert_eq!(data.diff.lines[80].block,Some(0));
 s.action(Cmd::Review(Resolve::Preview),w,cx);
 assert!(s.review.as_ref().unwrap().preview.is_none());
 assert!(!root.join(auto_copy).exists());
 let Some(pos)=click_target()else{return false};
 point(800000);
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 452=>{
 let Some(pos)=click_target()else{return false};
 assert_eq!(s.review.as_ref().unwrap().page,1);
 point(155032);
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 453=>{
 let Some(pos)=click_target()else{return false};
 let data=s.review.as_ref().unwrap().data.as_ref().unwrap();
 assert_eq!(data.diff.remaining(),0);
 assert!(!data.diff.from_disk(0));
 assert!(data.diff.from_disk(1));
 assert!(!data.diff.from_disk(2));
 point(155021);
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 454=>{
 let r=s.review.as_ref().unwrap();
 if r.preview.is_none(){return false}
 assert_eq!(r.preview.as_deref().unwrap(),build("Моя","Их\nМоё"));
 assert_eq!(r.page,0);
 let Some(pos)=click_target()else{return false};
 point(155034);
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 455=>{
 let Some(pos)=click_target()else{return false};
 assert_eq!(s.review.as_ref().unwrap().page,1);
 point(0);
 w.on_next_frame(move|w,cx|live_click(pos,false,w,cx))
 }
 456=>{
 if s.review.is_some(){return false}
 assert_eq!(s.tabs[s.active].n.path,auto_copy);
 assert_eq!(fs::read_to_string(root.join(auto_copy)).unwrap(),build("Моя","Их\nМоё"));
 assert_eq!(fs::read_to_string(root.join(auto)).unwrap(),build("Файл","Их\nB\n"));
 let draft=s.v.drafts().unwrap().into_iter().find(|d|d.path==auto).unwrap();
 assert_eq!(s.v.snapshot_text(auto,&draft).unwrap(),build("Моя","A\nМоё"));
 }
 457=>{
 s.tabs[s.active].e.update(cx,|ed,cx|ed.set_selected_range(0..6,cx));
 s.tabs[s.active].pinned=true;
 send="ctrl-w";
 }
 458=>{
 assert!(s.tabs.iter().all(|t|t.n.path!=auto_copy));
 send="ctrl-shift-t"
 }
 459=>{
 let t=&s.tabs[s.active];
 assert_eq!(t.n.path,auto_copy);
 assert!(t.pinned);
 assert_eq!(t.e.read(cx).selected_range(),0..6);
 s.action(Cmd::Split(true),w,cx);
 s.split.as_mut().unwrap().state.ratio=640;
 s.split.as_ref().unwrap().mirror.update(cx,|ed,cx|ed.set_selected_range(0..2,cx));
 s.action(Cmd::CloseOtherTab,w,cx);
 assert!(s.split.is_none());
 send="ctrl-shift-t"
 }
 460=>{
 let pane=s.split.as_ref().unwrap();
 assert!(pane.state.down && pane.state.second_active);
 assert_eq!(pane.state.ratio,640);
 assert_eq!(pane.mirror.read(cx).selected_range(),0..6);
 assert_eq!(s.tabs[s.active].e.read(cx).selected_range(),0..2);
 s.action(Cmd::MergeGroups,w,cx);
 s.action(Cmd::Close,w,cx);
 fs::write(root.join(auto_copy),"Я").unwrap();
 send="ctrl-shift-t"
 }
 461=>{
 let t=&s.tabs[s.active];
 assert_eq!(t.n.text,"Я");
 assert_eq!(t.e.read(cx).selected_range(),0..0);
 s.action(Cmd::Open(doc.into()),w,cx);
 assert!(s.pdf.active.is_some());
 s.action(Cmd::Close,w,cx);
 send="ctrl-shift-t"
 }
 462=>{
 assert!(s.pdf.active.is_some());
 s.action(Cmd::Close,w,cx);
 s.action(Cmd::Open("Доска.canvas".into()),w,cx);
 s.board.as_mut().unwrap().zoom=1.25;
 s.action(Cmd::Close,w,cx);
 send="ctrl-shift-t"
 }
 463=>{
 assert_eq!(s.board.as_ref().unwrap().zoom,1.25);
 s.action(Cmd::Close,w,cx);
 s.action(Cmd::Open("Реестр.base".into()),w,cx);
 assert!(s.base.is_some());
 s.action(Cmd::Close,w,cx);
 send="ctrl-shift-t"
 }
 464=>{
 assert!(s.base.is_some());
 s.action(Cmd::Close,w,cx);
 s.edit_note("Site.md".into(),w,cx);
 }
 465=>{
 phase=if timings{238}else{470};return false
 }
 _=>unreachable!()
 }
 if !send.is_empty(){w.on_next_frame(move|w,cx|key(send,w,cx));}
 phase+=1;cx.notify();return false
 }
 if phase==530 && !edits.step(lab.path(),s,w,cx){return false}
 if phase==530 && !viewport.step(lab.path(),s,w,cx){return false}
 if phase==530 && !reader_scroll.step(lab.path(),s,w,cx){return false}
 #[cfg(not(windows))]
 if phase==530 {
     module_profile::isolated(lab.path(),s,w,cx);
     phase=113;return false
 }
 #[cfg(windows)]
 if phase==530 && !visits.step(lab.path(),s,w,cx){return false}
 #[cfg(windows)]
 if phase==530 && !visit_menu.step(lab.path(),s,w,cx){return false}
 #[cfg(windows)]
 if phase==530 && !hit_latency.step(lab.path(),s,w,cx){return false}
 #[cfg(windows)]
 if phase==530 && !modules.step(lab.path(),s,w,cx){return false}
 #[cfg(windows)]
 if phase==530 && !canvas_hits.step(lab.path(),s,w,cx){return false}
 #[cfg(windows)]
 if (530..=547).contains(&phase){
 let dir=lab.path().join("live-links");
 let caption="переход к разделу ".repeat(6);
 let inner=format!("Ж **[[./Цель#^id|{caption}готово]]** · *текст* ~~было~~ ==важно== `код`");
 let entries=[
 ("Старт.md","# Старт\n> [!warning]- Осторожно\n> Текст\n> > [!tip]- Пример\n> > Блок\n![[D/Внешняя]]\n![[Широкая.svg|2048]]\nКонтроль\n> [!info]-\n> Конец"),
 ("D/Внешняя.md","![[./Внутри]]"),
 ("D/Внутри.md",inner.as_str()),
 ("D/Цель.md","Первая\n\nТочно ^id"),
 ("Цель.md","Ошибочный путь"),
 ("Широкая.svg",r#"<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="200"><rect width="1600" height="200" fill="purple"/></svg>"#)];
 match phase{
 530=>{
    fs::create_dir_all(dir.join("D")).unwrap();
    for (name,text) in entries{fs::write(dir.join(name),text).unwrap();}
    s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
    s.left=false;s.right=false;
    s.edit_note("Старт.md".into(),w,cx);
    phase=537;cx.notify();return false;
 }
 537..=542=>{
    let e=&s.tabs[s.active].e;
    let raw=entries[0].1;
    let start=raw.find('>').unwrap();
    let map=e.read(cx).display_map();
    assert_eq!(e.read(cx).value().as_ref(),raw);
    match phase{
        537|538=>{
            if !map.is_fold_candidate(1){return false}
            assert_eq!(map.is_buffer_line_hidden(2),phase==537);
            assert!(map.is_buffer_line_hidden(4) && map.is_buffer_line_hidden(9),"folds {:?}, candidates {:?}, hidden {:?}, sel {:?}",map.folded_ranges(),e.read(cx).fold_candidates(),(0..10).map(|i|map.is_buffer_line_hidden(i)).collect::<Vec<_>>(),e.read(cx).selected_range());
            let editor=e.clone();
            w.on_next_frame(move|w,cx|{
                // Embedded media may have changed line positions since the last tick.
                let pos=editor.read(cx).range_to_bounds(&(start..start+1)).unwrap().center();
                live_click(pos,false,w,cx);
            });
        }
        539=>{
            assert!(map.is_buffer_line_hidden(2),"After second click: folds {:?}, selection {:?}",map.folded_ranges(),e.read(cx).selected_range());
            s.action(Cmd::Jump(4),w,cx);
        }
        540=>{
            assert!(!map.is_buffer_line_hidden(4) && map.is_buffer_line_hidden(9));
            let at=raw.find("> > Блок").unwrap();
            assert_eq!(e.read(cx).selected_range(),at..at);
            w.on_next_frame(move|w,cx|key("ctrl-end",w,cx));
        }
        541=>{
            assert!(!map.is_buffer_line_hidden(9));
            assert_eq!(e.read(cx).selected_range(),raw.len()..raw.len());
            s.action(Cmd::Jump(0),w,cx);
        }
        _=>{
            eprintln!("Live fold toggle nested jump and EOF caret OK");
            phase=535;cx.notify();return false;
        }
    }
 }
 535|536=>{
    let e=&s.tabs[s.active].e;
    let raw=entries[0].1;
    let start=raw.find('>').unwrap();
    let end=raw.find(" Осторожно").unwrap();
    let Some(bounds)=e.read(cx).range_to_bounds(&(start..end)) else{return false};
    let width=f32::from(bounds.size.width);
    assert_eq!(e.read(cx).value().as_ref(),raw);
    if phase==535{
        if !(2.0..40.0).contains(&width){return false}
        let pos=e.read(cx).range_to_bounds(&(end+1..end+1+"Осторожно".len())).unwrap().center();
        w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
    }else{
        assert!(width>50.,"active callout width {width}");
        assert!((end+1..=end+1+"Осторожно".len()).contains(&e.read(cx).selected_range().start));
        eprintln!("Live callout projected, revealed and source unchanged OK");
        s.action(Cmd::Split(false),w,cx);
        phase=543;cx.notify();return false;
    }
 }
 543|544=>{
    let p=s.split.as_ref().unwrap();
    if !p.mirror.read(cx).display_map().is_fold_candidate(1){return false}
    if phase==543 {
        // A newly split view inherits the current folds. Collapse just the
        // mirror before verifying independent state across two switches.
        p.mirror.update(cx, |e,cx| e.set_folded(1,true,cx));
    }
    assert_eq!(p.mirror.read(cx).display_map().is_buffer_line_hidden(2),phase==543);
    assert_eq!(s.tabs[s.active].e.read(cx).display_map().is_buffer_line_hidden(2),phase==544);
    s.action(Cmd::SwitchGroup,w,cx);
 }
 545=>{
    let e=&s.tabs[s.active].e;
    assert!(!e.read(cx).display_map().is_buffer_line_hidden(2));
    e.update(cx,|e,cx|e.apply_highlighter_fold_candidates(vec![gpui_component::input::FoldRange::new(1,10)],cx));
 }
 546=>{
    let e=s.tabs[s.active].e.read(cx);
    assert!(e.fold_candidates().contains(&gpui_component::input::FoldRange::new(1,5)));
    assert!(!e.display_map().is_buffer_line_hidden(2));
    assert!(!e.display_map().is_buffer_line_hidden(5));
    s.change_setting(super::settings::Setting::Live,w,cx).unwrap();
 }
 547=>{
    let p=s.split.as_ref().unwrap();
    assert!(!p.mirror.read(cx).display_map().is_buffer_line_hidden(2));
    s.change_setting(super::settings::Setting::Live,w,cx).unwrap();
    eprintln!("Live fold exchange, late highlights and source mode OK");
    phase=531;cx.notify();return false;
 }
 531|533=>{
    let p=s.split.as_ref().unwrap();
    if phase==531{
        if !p.mirror.read(cx).display_map().is_fold_candidate(1){return false}
        assert!(p.mirror.read(cx).display_map().is_buffer_line_hidden(2));
        assert!(!s.tabs[s.active].e.read(cx).display_map().is_buffer_line_hidden(2));
        eprintln!("Live independent fold in mirror OK");
    }
    let media=if phase==531{&p.live.1}else{&s.tabs[s.active].live.1};
    let Some((_,size))=media.painted.get() else{return false};
    assert!(f32::from(size.width)<2048. && f32::from(size.width)>50.);
    assert!((f32::from(size.width)-8.*f32::from(size.height)).abs()<0.1);
    let Some(pos)=media.cards.last_link() else{return false};
    let control=phase==533;
    w.on_next_frame(move|w,cx|live_click(pos,control,w,cx));
 }
 532|534=>{
    let t=&s.tabs[s.active];
    let editor=if phase==534 {
        let linked=s.selected_link(false).expect("Ctrl-click opens a linked view");
        assert_eq!(linked.path(s),"D/Цель.md");
        linked.editor().unwrap()
    }else{
        assert_eq!(t.n.path,"D/Цель.md");
        t.e.clone()
    };
    assert_eq!(editor.read(cx).selected_range(),"Первая\n\n".len().."Первая\n\n".len());
    assert!(s.split.as_ref().unwrap().state.second_active);
    if phase==532{
        w.on_next_frame(move|w,cx|key("alt-left",w,cx));
    }else{
        for (name,text) in entries{assert_eq!(fs::read_to_string(dir.join(name)).unwrap(),text);}
        eprintln!("Live wrapped nested link, group, block and wide SVG OK");
        phase=550;return false;
    }
 }
 _=>unreachable!()
 }
 phase+=1;cx.notify();return false;
 }
 #[cfg(windows)]
 if (550..=585).contains(&phase){
 use super::live_table::{Cells,write_cells,read_cells};
 let dir=lab.path().join("live-table");
 let raw="# Планы\n\n| Проект | Счёт | Где |\n| :--- | ---: | :---: |\n| **Ёж** | 42 | [[Цель\\|сюда]] |\n| Встреча | 1 | *дома* |\n\nКонец";
 let start=raw.find("42").unwrap();
 match phase{
 550=>{
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("Обзор.md"),raw).unwrap();
    fs::write(dir.join("Цель.md"),"Переход").unwrap();
    s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
    s.left=false;s.right=false;
    s.edit_note("Обзор.md".into(),w,cx);
 }
 551=>{
    let e=s.tabs[s.active].e.read(cx);
    let first=raw.find("Ёж").unwrap();
    let Some(left)=e.range_to_bounds(&(first..first+"Ёж".len()))else{return false};
    let Some(bounds)=e.range_to_bounds(&(start..start+2))else{return false};
    let pos=bounds.center();
    if pos.x<left.center().x+gpui::px(100.){return false}
    w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 552=>{
    let e=s.tabs[s.active].e.read(cx);
    assert!((start..=start+2).contains(&e.selected_range().start));
    w.on_next_frame(move|w,cx|key("tab",w,cx));
 }
 553=>{
    let e=s.tabs[s.active].e.read(cx);
    assert_eq!(&raw[e.selected_range()],r"[[Цель\|сюда]]");
    w.on_next_frame(move|w,cx|key("shift-tab",w,cx));
 }
 554=>{
    let e=s.tabs[s.active].e.read(cx);
    assert_eq!(&raw[e.selected_range()],"42");
    assert_eq!(e.value().as_ref(),raw);
    let first=raw.find("Ёж").unwrap();
    let x=e.range_to_bounds(&(start..start+2)).unwrap().center().x;
    assert!(x>e.range_to_bounds(&(first..first+"Ёж".len())).unwrap().center().x+gpui::px(100.));
    let last=raw.find("*дома*").unwrap();
    s.tabs[s.active].e.update(cx,|ed,cx|ed.set_selected_range(last..last,cx));
    w.on_next_frame(move|w,cx|key("tab",w,cx));
    phase=557;cx.notify();return false;
 }
 557|559=>{
    let e=s.tabs[s.active].e.read(cx);
    let at=raw.find("\n\nКонец").unwrap();
    assert_eq!(e.value().as_ref(),raw.replace("\n\nКонец","\n|  |  |  |\n\nКонец"));
    if phase==557{assert_eq!(e.selected_range(),at+3..at+3);}
    w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
 }
 558=>{
    assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),raw);
    w.on_next_frame(move|w,cx|key("ctrl-y",w,cx));
 }
 560=>{
    assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),raw);
    s.tabs[s.active].e.update(cx,|ed,cx|ed.set_selected_range(start..start+2,cx));
    s.action(Cmd::Table(vault::TableAction::ColumnRight),w,cx);
 }
 561=>{
    let e=s.tabs[s.active].e.read(cx);
    let text=e.value();
    assert!(text.contains("| Проект | Где | Счёт |"));
    assert!(text.contains("| :--- | :---: | ---: |"));
    assert!(text.contains(r"| **Ёж** | [[Цель\|сюда]] | 42 |"));
    assert_eq!(&text[e.selected_range()],"42");
    w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
 }
 562=>{
    let e=s.tabs[s.active].e.read(cx);
    assert_eq!(e.value().as_ref(),raw);
    assert_eq!(e.selected_range(),start..start+2);
    s.action(Cmd::Table(vault::TableAction::RowDown),w,cx);
 }
 563=>{
    let e=s.tabs[s.active].e.read(cx);
    let text=e.value();
    assert!(text.find("Встреча").unwrap()<text.find("Ёж").unwrap());
    assert_eq!(&text[e.selected_range()],"42");
    w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
 }
 564=>{
    let e=s.tabs[s.active].e.read(cx);
    assert_eq!(e.value().as_ref(),raw);
    s.action(Cmd::Save,w,cx);
 }
 565=>{
    let path=dir.join("Обзор.md");
    assert_eq!(fs::read_to_string(&path).unwrap(),raw);
    fs::write(&path,"Другая ревизия").unwrap();
    let id=s.tabs[s.active].e.entity_id();
    assert!(s.format_note(id,&Cmd::Table(vault::TableAction::RemoveColumn),w,cx).is_err());
    assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),raw);
    assert_eq!(fs::read_to_string(&path).unwrap(),"Другая ревизия");
    fs::write(&path,raw).unwrap();
    eprintln!("Markdown table append, move, undo, redo and revision guard OK");
    s.left=true;s.right=true;
    s.action(Cmd::Split(false),w,cx);
 }
 566=>{
    let end=raw.find("*дома*").unwrap()+"*дома*".len();
    s.tabs[s.active].e.update(cx,|ed,cx|ed.set_selected_range(start..end,cx));
    s.action(Cmd::Cells(Cells::CopyRange),w,cx);
    assert_eq!(read_cells(cx).unwrap(),"42\t[[Цель\\|сюда]]\n1\t*дома*");
 }
 567=>{
    let t=&s.tabs[s.active];
    assert_eq!(t.live.dimensions(t.e.read(cx)),Some((2,2)),"selection {:?}, live {}, {}",t.e.read(cx).selected_range(),s.workspace.live,s.status);
    s.action(Cmd::Cells(Cells::ClearContents),w,cx);
    phase=576;cx.notify();return false;
 }
 576=>{
    let text=s.tabs[s.active].e.read(cx).value();
    assert!(text.contains("| **Ёж** |  |  |\n| Встреча |  |  |"));
    assert_eq!(s.split.as_ref().unwrap().mirror.read(cx).value(),text);
    s.action(Cmd::Cells(Cells::PasteBlock),w,cx);
    phase=568;cx.notify();return false;
 }
 568=>{
    assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),raw);
    s.action(Cmd::SwitchGroup,w,cx);
    assert!(s.split.as_ref().unwrap().state.second_active);
    s.tabs[s.active].e.update(cx,|ed,cx|ed.set_selected_range(start..start,cx));
    write_cells("7\tА|Б\tверх\r\n8\tЮг\tниз\r\n9\tПоле\t🌱\r\n".into(),cx);
    w.on_next_frame(move|w,cx|key("ctrl-v",w,cx));
 }
 569|571=>{
    let t=&s.tabs[s.active];
    let text=t.e.read(cx).value();
    assert!(text.contains("| **Ёж** | 7 | А\\|Б | верх |\n| Встреча | 8 | Юг | низ |\n|  | 9 | Поле | 🌱 |"),"{text}");
    assert_eq!(text,s.split.as_ref().unwrap().mirror.read(cx).value());
    w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
 }
 570=>{
    assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),raw);
    w.on_next_frame(move|w,cx|key("ctrl-y",w,cx));
 }
 572=>{
    assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),raw);
    // Finish the earlier undo before checking the rejection status on
    // the next frame. Its periodic save can otherwise replace the message.
    assert!(s.sync(w,cx),"{}",s.status);
    assert_eq!(fs::read_to_string(dir.join("Обзор.md")).unwrap(),raw);
    write_cells("a\tb\nc".into(),cx);
    w.on_next_frame(move|w,cx|key("ctrl-v",w,cx));
 }
 573=>{
    assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),raw);
    assert_eq!(fs::read_to_string(dir.join("Обзор.md")).unwrap(),raw);
    assert_eq!(s.split.as_ref().unwrap().mirror.read(cx).value().as_ref(),raw);
    assert!(s.status.contains("разное число"),"{}",s.status);
    s.action(Cmd::SwitchGroup,w,cx);
    assert!(!s.split.as_ref().unwrap().state.second_active);
    s.tabs[s.active].e.update(cx,|ed,cx|ed.set_selected_range(start..start,cx));
    w.on_next_frame(move|w,cx|key("tab",w,cx));
 }
 574=>{
    let e=s.tabs[s.active].e.read(cx);
    assert_eq!(&raw[e.selected_range()],r"[[Цель\|сюда]]");
    assert_eq!(e.value().as_ref(),raw);
    s.action(Cmd::MergeGroups,w,cx);
    s.action(Cmd::Save,w,cx);
    s.left=false;s.right=false;
 }
 575=>{
    assert_eq!(fs::read_to_string(dir.join("Обзор.md")).unwrap(),raw);
    eprintln!("Markdown rectangular copy clear paste, split undo redo and rejected TSV OK");
    s.tabs[s.active].e.update(cx,|ed,cx|ed.set_selected_range(start..start+2,cx));
    phase=577;cx.notify();return false;
 }
 577|579|581|583=>{
    let stale=phase==583;
    let column=phase!=579;
    let points=super::live::grips::POSITIONS.with_borrow(Clone::clone);
    let at=|axis,slot|points.iter().find(|p|p.0==axis && p.1==slot).map(|p|p.2);
    let Some(from)=at(column,0)else{return false};
    let Some(to)=at(phase==577 || stale,if phase==577{2}else{1})else{return false};
    w.on_next_frame(move|w,cx|{
        use gpui::{MouseButton,MouseDownEvent,MouseMoveEvent,MouseUpEvent,PlatformInput};
        let button=MouseButton::Left;
        w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:from,pressed_button:None,modifiers:Default::default()}),cx);
        w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position:from,click_count:1,modifiers:Default::default(),first_mouse:false}),cx);
        for position in [from+(to-from)*0.45,to]{
            w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:Some(button),modifiers:Default::default()}),cx);
        }
        let file=dir.join("Обзор.md");
        if stale{fs::write(&file,"Изменено во время переноса").unwrap();}
        w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position:to,click_count:1,modifiers:Default::default()}),cx);
        if stale{
            assert_eq!(fs::read_to_string(&file).unwrap(),"Изменено во время переноса");
            fs::write(&file,raw).unwrap();
        }
    });
 }
 578|580=>{
    let e=s.tabs[s.active].e.read(cx);
    let text=e.value();
    if phase==578{
        assert!(text.contains("| Счёт | Где | Проект |\n| ---: | :---: | :--- |"),"{text}");
        assert!(text.contains(r"| 42 | [[Цель\|сюда]] | **Ёж** |"));
    }else{
        assert!(text.find("Встреча").unwrap()<text.find("Ёж").unwrap(),"{text}");
    }
    w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
 }
 582=>{
    let e=s.tabs[s.active].e.read(cx);
    assert_eq!(e.value().as_ref(),raw);
    assert_eq!(e.selected_range(),start..start+2);
    s.action(Cmd::Save,w,cx);
 }
 584=>{
    assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),raw);
    assert!(s.status.contains("Заметка изменилась"),"{}",s.status);
    eprintln!("Markdown grip disk revision guard OK");
 }
 585=>{
    assert_eq!(fs::read_to_string(dir.join("Обзор.md")).unwrap(),raw);
    eprintln!("Markdown grip row and column drag, cross-axis rejection and undo OK");
    TABLE_LAYOUT.with_borrow_mut(|slot|*slot=None);
    s.action(Cmd::Read,w,cx);
    phase=555;cx.notify();return false;
 }
 555=>{
    let Some(pos)=TABLE_LAYOUT.with_borrow(|saved|saved.as_ref().and_then(|l|l.position_for_index(0)))else{return false};
    assert_eq!(s.page.iter().filter(|r|r.table.is_some()).count(),3);
    let pos=pos+gpui::point(gpui::px(5.),gpui::px(7.));
    w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 556=>{
    assert_eq!(s.tabs[s.active].n.path,"Цель.md");
    assert_eq!(fs::read_to_string(dir.join("Обзор.md")).unwrap(),raw);
    eprintln!("Markdown table alignment, Tab and centered link OK");
    phase=590;return false;
 }
 _=>unreachable!()
 }
 phase+=1;cx.notify();return false;
 }
 #[cfg(windows)]
 if (590..=648).contains(&phase){
 let dir=lab.path().join("figures");
 let raw=r"# Уравнения

Текст $E=mc^2$ и **длинный абзац**. Слова между формулами проверяют перенос на следующую строку. Слова между формулами проверяют перенос на следующую строку. Слова между формулами проверяют перенос на следующую строку. Слова между формулами проверяют перенос на следующую строку. Затем $x^2$.

$$
\frac{1}{\sqrt{2}}
$$

~~~mermaid
flowchart LR
A[Старт] --> B[Готово]
~~~

Конец";
 let paste_text="---\nid: 007\n---\n😺 фото здесь";
 let paste_raw="\u{feff}---\r\nid: 007\r\n---\r\n😺 фото здесь";
 let clipboard_png=||{
    let mut dst=std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(48,24).write_to(&mut dst,image::ImageFormat::Png).unwrap();
    dst.into_inner()
 };
 let tall="# Абзац\n\nДо ![[Образец.svg]] после ![Круг|120](Второй%20рисунок.svg).\nСледующая строка";
 let cells=r"# Ячейки

| Фото | Схема | Формула |
| :--- | :---: | ------: |
| ![[Образец.svg\|24]] | ![Путь\|32x20](Второй%20рисунок.svg) | $x^2$ |
| ![[Образец.svg]] | Текст | 42 |

Конец";
 let narrow="# Узкая колонка\n\nКартинка ![[Образец.svg|16]] и достаточно длинная строка для проверки переноса вложенной картинки в редакторе. Другой файл ![Ещё|16](Второй%20рисунок.svg).\n\n![[Образец.svg|1600x200]]\n\nКонец";
 let photos="# Фото\n\nСлева ![[Образец.svg|20]] и $x^2$ справа ![Путь|18](Второй%20рисунок.svg).\n\n![[Образец.svg|80]]\n\nКонец";
 let eof="# Начало\n> [!info]+ Выноска\n> Видно\n\n$$\nx^2\n$$";
 let parent="# Вложение\n\n![[Детали]]\n\nКонец";
 let nested=r"Ж $x+1$ и **описание** для проверки переноса формулы внутри карточки с длинной строкой русского текста. Продолжение до второй формулы, которая должна быть ниже первой. Продолжение до второй формулы, которая должна быть ниже первой. $y+2$ и [[Цель|ссылка]].

$$
x^3
$$

~~~mermaid
flowchart LR
A[Вход] --> B[Выход]
~~~

![[Образец.svg|80]]

Значок ![[Образец.svg|20]] здесь";
 let figures=vault::figures(raw);
 assert_eq!(figures.len(),4);
 match phase{
 590=>{
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("A.md"),raw).unwrap();
    fs::write(dir.join("Ячейки.md"),cells).unwrap();
    fs::write(dir.join("Абзац.md"),tall).unwrap();
    fs::write(dir.join("Вставка.md"),paste_raw).unwrap();
    for (name,text) in [("Обзор.md",parent),("Детали.md","![[Внутри]]"),("Внутри.md",nested),("Цель.md","Открыто"),("Образец.svg",RESTART_SVG),("Финал.md",eof),("Фото.md",photos),("Узкая.md",narrow),("Второй рисунок.svg",RESTART_SVG)]{
        fs::write(dir.join(name),text).unwrap();
    }
    s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
    s.left=false;s.right=false;
    s.edit_note("A.md".into(),w,cx);
 }
 591=>{
    if !figures.iter().all(|f|s.figures.ready(&f.figure)){return false}
    let t=&s.tabs[s.active];
    let Some((line,size))=t.live.1.painted.get()else{return false};
    if line!=figures[3].first{return false}
    assert_eq!(t.live.1.tile_rows(),figures[2..].iter().map(|f|f.first).collect::<Vec<_>>());
    assert!(size.width>gpui::px(80.) && size.height>gpui::px(12.));
    let images=t.live.1.inline.borrow();
    assert_eq!(images.len(),2);
    let Some(left)=images[0].painted.get()else{return false};
    let Some(right)=images[1].painted.get()else{return false};
    assert!(left.bottom()<=right.top() && left.size.width>gpui::px(10.));
    let pos=right.center();
    w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 592=>{
    let t=&s.tabs[s.active];
    if !t.live.1.inline.borrow().is_empty(){return false}
    assert!(figures[..2].iter().all(|f|s.figures.ready(&f.figure)));
    let caret=t.e.read(cx).selected_range().start;
    assert!((figures[1].range.start..=figures[1].range.end).contains(&caret));
    let map=t.e.read(cx).display_map();
    for f in &figures[2..]{
        assert!(!map.is_buffer_line_hidden(f.first));
        assert!((f.first+1..=f.last).all(|line|map.is_buffer_line_hidden(line)));
        assert!(!map.is_buffer_line_hidden(f.last+1));
    }
    let hits=t.live.1.hits.borrow();
    if hits.len()!=2{return false}
    let pos=hits[1].0.center();
    w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 593=>{
    let t=&s.tabs[s.active];
    if waiting>0 && waiting%10==0{
        eprintln!("Figure tiles {:?}, painted {:?}, caret {:?}",t.live.1.tile_rows(),t.live.1.painted.get(),t.e.read(cx).selected_range());
    }
    let Some((line,_))=t.live.1.painted.get()else{return false};
    if line!=figures[2].first{return false}
    assert_eq!(t.e.read(cx).selected_range().start,raw.find("flowchart").unwrap());
    assert!(!t.e.read(cx).display_map().is_buffer_line_hidden(figures[3].last));
    assert!(t.e.read(cx).display_map().is_buffer_line_hidden(figures[2].last));
    if !figures[..2].iter().all(|f|s.figures.ready(&f.figure)){return false}
    let restored=t.live.1.inline.borrow();
    assert_eq!(restored.len(),2);
    if restored.iter().any(|i|i.painted.get().is_none()){return false}
    assert_eq!(t.live.1.tile_rows(),figures[2..3].iter().map(|f|f.first).collect::<Vec<_>>());
    assert_eq!(t.e.read(cx).value().as_ref(),raw);
    w.on_next_frame(move|w,cx|key("ctrl-a",w,cx));
 }
 594=>{
    let t=&s.tabs[s.active];
    let e=t.e.read(cx);
    assert_eq!(e.selected_range(),0..raw.len());
    assert!(t.live.1.blocks.borrow().is_empty());
    assert!(figures.iter().all(|f|!e.display_map().is_buffer_line_hidden(f.last)));
    let before=figures[2].range.start-1;
    t.e.update(cx,|ed,cx|ed.set_selected_range(before..before,cx));
    w.on_next_frame(move|w,cx|key("down",w,cx));
 }
 595=>{
    let t=&s.tabs[s.active];
    let e=t.e.read(cx);
    assert!(figures[2].range.contains(&e.selected_range().start),"caret {:?}",e.selected_range());
    assert!(!e.display_map().is_buffer_line_hidden(figures[2].last));
    assert_eq!(e.value().as_ref(),raw);
    s.action(Cmd::Read,w,cx);
 }
 596=>{
    if !figures.iter().all(|f|s.figures.ready(&f.figure)) || s.page.is_empty(){return false}
    assert_eq!(s.page.iter().flat_map(|l|&l.spans).filter(|(_,a)|matches!(a,vault::Inline::Formula(_))).count(),3);
    assert_eq!(s.page.iter().filter_map(|l|l.code.as_ref()?.header.as_ref()?.diagram.as_ref()).count(),1);
    s.action(Cmd::Read,w,cx);
 }
 597=>{
    assert_eq!(fs::read_to_string(dir.join("A.md")).unwrap(),raw);
    eprintln!("Figure worker, math and Mermaid in reader and live, active source and bytes OK");
    s.edit_note("Обзор.md".into(),w,cx);
 }
 598..=600=>{
    let t=&s.tabs[s.active];
    let cards=&t.live.1.cards;
    if cards.painted_images.get()!=6 || cards.last_link().is_none(){
        if waiting%10==0 {eprintln!("Card images {}, link {:?}, light {}",cards.painted_images.get(),cards.last_link(),s.appearance.light)}
        return false
    }
    let light=phase==599;
    assert_eq!(s.appearance.light,light);
    assert!(cards.figures_verified(light));
    if phase==600{
        let pos=cards.last_link().unwrap();
        w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
    }else{
        s.change_setting(super::settings::Setting::Theme,w,cx).unwrap();
    }
 }
 601=>{
    assert_eq!(s.tabs[s.active].n.path,"Цель.md");
    for (name,text) in [("Обзор.md",parent),("Детали.md","![[Внутри]]"),("Внутри.md",nested),("Цель.md","Открыто"),("Образец.svg",RESTART_SVG),("Финал.md",eof),("Фото.md",photos),("Узкая.md",narrow),("Второй рисунок.svg",RESTART_SVG)]{
        assert_eq!(fs::read_to_string(dir.join(name)).unwrap(),text);
    }
    eprintln!("Nested math, diagram, SVG, theme change, wrapped link and bytes OK");
    s.edit_note("Финал.md".into(),w,cx);
 }
 602=>{
    let t=&s.tabs[s.active];
    let e=t.e.read(cx);
    if !e.display_map().is_fold_candidate(1)||t.live.1.hits.borrow().is_empty(){return false}
    assert!(e.display_map().is_buffer_line_hidden(6));
    assert!(!e.display_map().is_buffer_line_hidden(2));
    t.e.update(cx,|ed,cx|assert!(ed.set_folded(1,true,cx)));
    w.on_next_frame(move|w,cx|key("ctrl-end",w,cx));
 }
 603=>{
    let t=&s.tabs[s.active];
    let e=t.e.read(cx);
    assert_eq!(e.selected_range(),eof.len()..eof.len());
    assert!(!e.display_map().is_buffer_line_hidden(6));
    assert!(e.display_map().is_buffer_line_hidden(2));
    let at=eof.find("x^2").unwrap()+3;
    t.e.update(cx,|ed,cx|{
        ed.set_selected_range(at..at,cx);
        ed.replace_text_in_range(None,"+1",w,cx);
    });
 }
 604=>{
    let t=&s.tabs[s.active];
    let e=t.e.read(cx);
    let edited=eof.replace("x^2","x^2+1");
    assert_eq!(e.value().as_ref(),edited);
    assert!(!e.display_map().is_buffer_line_hidden(6));
    assert!(t.conflict.is_none(),"{:?}",t.conflict);
    // Let the real periodic save commit both revisions, without forcing a sync.
    if t.n.text!=edited{return false}
    assert!(t.draft.is_none());
    assert_eq!(fs::read_to_string(dir.join("Финал.md")).unwrap(),edited);
    eprintln!("Live figure edit autosaved before undo OK");
    w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
 }
 605=>{
    let e=s.tabs[s.active].e.read(cx);
    assert_eq!(e.value().as_ref(),eof);
    w.on_next_frame(move|w,cx|key("ctrl-home",w,cx));
 }
 606=>{
    let t=&s.tabs[s.active];
    let e=t.e.read(cx);
    if t.live.1.hits.borrow().is_empty()|| !e.display_map().is_fold_candidate(1){return false}
    assert!(e.display_map().is_buffer_line_hidden(6));
    assert!(e.display_map().is_buffer_line_hidden(2));
    assert_eq!(e.value().as_ref(),eof);
    assert!(t.conflict.is_none(),"{:?}",t.conflict);
    if t.n.text!=eof{return false}
    assert!(t.draft.is_none());
    assert_eq!(fs::read_to_string(dir.join("Финал.md")).unwrap(),eof);
    eprintln!("Live figure EOF selection, edit, undo and independent fold OK");
    s.edit_note("Обзор.md".into(),w,cx);
 }
 607=>{
    let t=&s.tabs[s.active];
    let cards=&t.live.1.cards;
    if cards.painted_images.get()!=6{return false}
    let hits=cards.pictures.areas.borrow();
    assert_eq!(hits.len(),2);
    let pos=hits[1].0.center();
    w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 608|611|613=>{
    let expected=if phase==611{"Второй рисунок.svg"}else{"Образец.svg"};
    assert_eq!(s.zoom.as_deref(),Some(expected));
    if s.pictures.dimensions(expected)!=Some((100,70)){return false}
    w.on_next_frame(move|w,cx|key("escape",w,cx));
 }
 609=>{
    assert!(s.zoom.is_none());
    s.edit_note("Фото.md".into(),w,cx);
 }
 610|612=>{
    let t=&s.tabs[s.active];
    assert!(s.zoom.is_none());
    let m=&t.live.1;
    let hits=m.pictures.areas.borrow();
    if hits.len()!=3 || m.inline.borrow().len()!=3{
        if waiting%10==0 {eprintln!("Photo hits {:?}, inline {}, tiles {:?}",*hits,m.inline.borrow().len(),m.tile_rows());}
        return false
    }
    assert_eq!(m.tile_rows(),[4]);
    assert_eq!(m.blocks.borrow().len(),1);
    assert_eq!(t.e.read(cx).selected_range(),0..0);
    let inline=m.inline.borrow();
    let first=inline[0].painted.get().unwrap();
    let math=inline[1].painted.get().unwrap();
    let last=inline[2].painted.get().unwrap();
    assert!(first.right()<math.left() && math.right()<last.left());
    let pos=if phase==610{last.center()}else{
        hits.iter().find(|(b,_)|b.size.width==gpui::px(80.)).unwrap().0.center()
    };
    w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 614=>{
    assert!(s.zoom.is_none());
    let t=&s.tabs[s.active];
    assert_eq!(t.e.read(cx).selected_range(),0..0);
    let at=photos.find("Образец").unwrap();
    t.e.update(cx,|ed,cx|ed.set_selected_range(at..at,cx));
 }
 615=>{
    let t=&s.tabs[s.active];
    if t.live.1.pictures.areas.borrow().len()!=1{return false}
    assert!(t.live.1.inline.borrow().is_empty());
    assert_eq!(t.e.read(cx).value().as_ref(),photos);
    let at=photos.rfind("Образец").unwrap();
    t.e.update(cx,|ed,cx|ed.set_selected_range(at..at,cx));
 }
 616=>{
    let t=&s.tabs[s.active];
    if t.live.1.pictures.areas.borrow().len()!=2{return false}
    assert!(t.live.1.blocks.borrow().is_empty());
    w.on_next_frame(move|w,cx|key("ctrl-home",w,cx));
 }
 617=>{
    let t=&s.tabs[s.active];
    if t.live.1.pictures.areas.borrow().len()!=3{return false}
    assert_eq!(t.e.read(cx).value().as_ref(),photos);
    for (name,text) in [("Фото.md",photos),("Узкая.md",narrow),("Второй рисунок.svg",RESTART_SVG),("Образец.svg",RESTART_SVG),("Обзор.md",parent),("Внутри.md",nested)]{
        assert_eq!(fs::read_to_string(dir.join(name)).unwrap(),text);
    }
    eprintln!("Live inline, block and nested image zoom, Esc, source reveal and bytes OK");
    pdf_size=Some(w.viewport_size());
    w.resize(gpui::size(gpui::px(610.),gpui::px(620.)));
    s.edit_note("Узкая.md".into(),w,cx);
 }
 618=>{
    let t=&s.tabs[s.active];
    let media=&t.live.1;
    let hits=media.pictures.areas.borrow();
    if hits.len()!=3 || w.viewport_size().width>gpui::px(650.){return false}
    let inline=media.inline.borrow();
    let first=inline[0].painted.get().unwrap();
    let second=inline[1].painted.get().unwrap();
    assert!(first.bottom()<=second.top());
    let (_,sz)=media.painted.get().unwrap();
    assert!(sz.width<=media.width().unwrap() && sz.width>gpui::px(100.));
    assert!((sz.width-sz.height*8.).abs()<gpui::px(0.1));
    let pos=second.center();
    w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 619=>{
    assert_eq!(s.zoom.as_deref(),Some("Второй рисунок.svg"));
    w.on_next_frame(move|w,cx|key("escape",w,cx));
 }
 620=>{
    let t=&s.tabs[s.active];
    assert!(s.zoom.is_none());
    if t.live.1.pictures.areas.borrow().len()!=3{return false}
    assert_eq!(t.e.read(cx).value().as_ref(),narrow);
    assert_eq!(fs::read_to_string(dir.join("Узкая.md")).unwrap(),narrow);
    w.resize(pdf_size.take().unwrap());
    eprintln!("Live narrow picture wrap, aspect ratio and zoom OK");
    s.action(Cmd::Split(false),w,cx);
 }
 621=>{
    let pane=s.split.as_ref().unwrap();
    assert!(!pane.state.second_active);
    pane.mirror.update(cx,|ed,cx|ed.set_selected_range(narrow.len()..narrow.len(),cx));
 }
 622=>{
    let pane=s.split.as_ref().unwrap();
    let hits=pane.live.1.pictures.areas.borrow();
    let Some((area,_))=hits.iter().find(|(b,_)|b.size.width>gpui::px(80.))else{return false};
    let pos=area.center();
    w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 623=>{
    assert_eq!(s.zoom.as_deref(),Some("Образец.svg"));
    assert!(s.split.as_ref().unwrap().state.second_active);
    if s.pictures.dimensions("Образец.svg")!=Some((100,70)){return false}
    let path=dir.join("Образец.svg");
    let stamp=s.v.image_stamp("Образец.svg").unwrap();
    let next=RESTART_SVG.replace("100","120");
    fs::write(&path,next).unwrap();
    fs::File::options().write(true).open(path).unwrap().set_modified(stamp.1).unwrap();
    assert_eq!(s.v.image_stamp("Образец.svg"),Some(stamp));
 }
 624=>{
    assert_eq!(s.zoom.as_deref(),Some("Образец.svg"));
    if s.pictures.dimensions("Образец.svg")!=Some((120,70)){return false}
    fs::remove_file(dir.join("Образец.svg")).unwrap();
 }
 625=>{
    assert_eq!(s.zoom.as_deref(),Some("Образец.svg"));
    if s.pictures.board_error("Образец.svg").is_none(){return false}
    assert!(s.pictures.dimensions("Образец.svg").is_none());
    fs::write(dir.join("Образец.svg"),RESTART_SVG).unwrap();
 }
 626=>{
    assert_eq!(s.zoom.as_deref(),Some("Образец.svg"));
    if s.pictures.dimensions("Образец.svg")!=Some((100,70)){return false}
    w.on_next_frame(move|w,cx|key("escape",w,cx));
 }
 627=>{
    assert!(s.zoom.is_none());
    let t=&s.tabs[s.active];
    let e=t.e.read(cx);
    let pane=s.split.as_ref().unwrap();
    assert!(pane.state.second_active);
    assert_eq!(e.selected_range(),narrow.len()..narrow.len());
    assert_eq!(pane.mirror.read(cx).selected_range(),0..0);
    assert!(e.focus_handle(cx).is_focused(w));
    if t.live.1.pictures.areas.borrow().len()!=3 || pane.live.1.pictures.areas.borrow().len()!=3{return false}
    s.action(Cmd::MergeGroups,w,cx);
 }
 628=>{
    assert!(s.split.is_none());
    assert_eq!(fs::read_to_string(dir.join("Узкая.md")).unwrap(),narrow);
    assert_eq!(fs::read_to_string(dir.join("Образец.svg")).unwrap(),RESTART_SVG);
    eprintln!("Split picture focus, same-stamp replacement, delete and recovery OK");
    if s.pictures.dimensions("Второй рисунок.svg")!=Some((100,70)){return false}
    let path=dir.join("Второй рисунок.svg");
    let stamp=s.v.image_stamp("Второй рисунок.svg").unwrap();
    fs::write(&path,RESTART_SVG.replace("100","140")).unwrap();
    fs::File::options().write(true).open(path).unwrap().set_modified(stamp.1).unwrap();
    assert_eq!(s.v.image_stamp("Второй рисунок.svg"),Some(stamp));
 }
 629=>{
    assert!(s.zoom.is_none());
    if s.pictures.dimensions("Второй рисунок.svg")!=Some((140,70)){return false}
    let t=&s.tabs[s.active];
    let hits=t.live.1.pictures.areas.borrow();
    let Some((area,_))=hits.iter().find(|(_,p)|p.as_ref()=="Второй рисунок.svg")else{return false};
    // The decoder can publish the new dimensions before GPUI paints the hit areas.
    // Wait only for the previous 100:70 frame. Other geometry is an immediate error.
    if waiting<5 && area.size.width==gpui::px(16.) && (f32::from(area.size.height)-11.2).abs()<0.001{
        eprintln!("Previous SVG frame at phase 629, wait {waiting}");
        return false
    }
    assert_eq!(area.size,gpui::size(gpui::px(16.),gpui::px(8.)));
    fs::write(dir.join("Второй рисунок.svg"),RESTART_SVG).unwrap();
 }
 630=>{
    if s.pictures.dimensions("Второй рисунок.svg")!=Some((100,70)){return false}
    assert_eq!(fs::read_to_string(dir.join("Второй рисунок.svg")).unwrap(),RESTART_SVG);
    assert_eq!(fs::read_to_string(dir.join("Узкая.md")).unwrap(),narrow);
    eprintln!("Live same-stamp preview rotation and new image geometry OK");
    s.edit_note("Ячейки.md".into(),w,cx);
 }
 631=>{
    let t=&s.tabs[s.active];
    let media=&t.live.1;
    let items=media.inline.borrow();
    if items.len()!=4 || items.iter().any(|i|i.painted.get().is_none()){
        if waiting%10==0 {eprintln!("Table inline {}, tiles {:?}, hits {:?}",items.len(),media.tile_rows(),media.pictures.areas.borrow());}
        return false
    }
    assert!(media.tile_rows().is_empty());
    let rects=items.iter().map(|i|i.painted.get().unwrap()).collect::<Vec<_>>();
    assert_eq!(rects[0].size.width,gpui::px(24.));
    assert_eq!(rects[3].size,gpui::size(gpui::px(100.),gpui::px(70.)));
    let next=t.e.read(cx).row_bounds(7).unwrap();
    assert!(rects[3].bottom()<=next.top());
    assert!(rects[0].right()<rects[1].left() && rects[1].right()<rects[2].left());
    assert!(rects[2].bottom()<=rects[3].top());
    assert!((rects[0].left()-rects[3].left()).abs()<gpui::px(1.));
    assert!((rects[2].right()-rects[0].left())>media.width().unwrap()*0.7);
    let pos=rects[1].center();
    w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 632=>{
    assert_eq!(s.zoom.as_deref(),Some("Второй рисунок.svg"));
    w.on_next_frame(move|w,cx|key("escape",w,cx));
 }
 633=>{
    let t=&s.tabs[s.active];
    if t.live.1.pictures.areas.borrow().len()!=3{return false}
    let at=cells.find("Образец").unwrap();
    t.e.update(cx,|ed,cx|ed.set_selected_range(at..at,cx));
    w.on_next_frame(move|w,cx|key("tab",w,cx));
 }
 634=>{
    let t=&s.tabs[s.active];
    assert_eq!(&cells[t.e.read(cx).selected_range()],r"![Путь\|32x20](Второй%20рисунок.svg)");
    assert_eq!(t.live.1.inline.borrow().len(),1);
    assert_eq!(t.e.read(cx).value().as_ref(),cells);
    s.action(Cmd::Split(false),w,cx);
    READING_IMAGE.with(|target|target.replace(("Второй рисунок.svg".into(),None)));
    s.action(Cmd::OtherRead,w,cx);
 }
 635=>{
    let pane=s.split.as_ref().unwrap();
    assert!(pane.state.reading && !pane.state.second_active && !s.preview());
    let Some(pos)=READING_IMAGE.with(|target|target.borrow().1)else{return false};
    assert!(pane.scroll.bounds().contains(&pos));
    w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 636=>{
    assert_eq!(s.zoom.as_deref(),Some("Второй рисунок.svg"));
    assert!(s.preview() && s.split.as_ref().unwrap().state.second_active);
    w.on_next_frame(move|w,cx|key("escape",w,cx));
 }
 637=>{
    assert!(s.zoom.is_none() && s.preview());
    assert!(s.view_focus.is_focused(w));
    let pane=s.split.as_ref().unwrap();
    assert!(!pane.state.reading && pane.state.second_active);
    assert_eq!(&cells[pane.mirror.read(cx).selected_range()],r"![Путь\|32x20](Второй%20рисунок.svg)");
    s.action(Cmd::SwitchGroup,w,cx);
 }
 638=>{
    let t=&s.tabs[s.active];
    assert!(!s.preview());
    assert_eq!(t.e.read(cx).value().as_ref(),cells);
    assert_eq!(&cells[t.e.read(cx).selected_range()],r"![Путь\|32x20](Второй%20рисунок.svg)");
    assert_eq!(fs::read_to_string(dir.join("Ячейки.md")).unwrap(),cells);
    s.action(Cmd::MergeGroups,w,cx);
    eprintln!("Live table picture and math cells, Tab, reader split focus and bytes OK");
    s.edit_note("Абзац.md".into(),w,cx);
 }
 639=>{
    let t=&s.tabs[s.active];
    let media=&t.live.1;
    let images=media.inline.borrow();
    if images.len()!=2 || images.iter().any(|i|i.painted.get().is_none()){return false}
    assert!(media.tile_rows().is_empty());
    let a=images[0].painted.get().unwrap();
    let b=images[1].painted.get().unwrap();
    assert_eq!(a.size,gpui::size(gpui::px(100.),gpui::px(70.)));
    assert_eq!(b.size,gpui::size(gpui::px(120.),gpui::px(84.)));
    assert!(a.right()<b.left());
    let next=t.e.read(cx).row_bounds(3).unwrap();
    assert!(b.bottom()<=next.top() && next.top()-b.bottom()<gpui::px(40.));
    let pos=gpui::point(b.center().x,b.bottom()-gpui::px(4.));
    w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
 }
 640=>{
    assert_eq!(s.zoom.as_deref(),Some("Второй рисунок.svg"));
    w.on_next_frame(move|w,cx|key("escape",w,cx));
 }
 641=>{
    let t=&s.tabs[s.active];
    assert!(s.zoom.is_none());
    if t.live.1.pictures.areas.borrow().len()!=2{return false}
    assert_eq!(t.e.read(cx).value().as_ref(),tall);
    assert_eq!(fs::read_to_string(dir.join("Абзац.md")).unwrap(),tall);
    eprintln!("Live tall inline images, shared row height and lower edge click OK");
    s.edit_note("Вставка.md".into(),w,cx);
 }
 642=>{
    let e=s.tabs[s.active].e.clone();
    assert_eq!(e.read(cx).value().as_ref(),paste_text);
    let clip=gpui::ClipboardItem::new_image(&gpui::Image{format:gpui::ImageFormat::Png,bytes:clipboard_png(),id:742});
    super::live_table::TEST_CLIP.with_borrow_mut(|v|*v=Some(clip));
    s.workspace.links=Default::default();
    let start=paste_text.find("фото").unwrap();
    e.update(cx,|e,cx|{e.focus(w,cx);e.set_selected_range(start..start+"фото".len(),cx)});
    assert!(s.note_paste(false,w,cx));
    e.update(cx,|e,cx|e.set_selected_range(0..0,cx));
 }
 643=>{
    if s.status.contains("Подготовка изображения"){return false}
    assert!(s.status.contains("Место вставки изменилось"),"{}",s.status);
    assert!(!fs::read_dir(&dir).unwrap().any(|e|e.unwrap().file_name().to_string_lossy().starts_with("Pasted")));
    let start=paste_text.find("фото").unwrap();
    s.tabs[s.active].e.update(cx,|e,cx|e.set_selected_range(start..start+"фото".len(),cx));
    w.on_next_frame(move|w,cx|key("ctrl-v",w,cx));
 }
 644|646=>{
    let t=&s.tabs[s.active];
    let value=t.e.read(cx).value();
    if value.as_ref()==paste_text && waiting<8{return false}
    let files=fs::read_dir(&dir).unwrap().flatten().filter_map(|f|f.file_name().into_string().ok()).filter(|n|n.starts_with("Pasted")).collect::<Vec<_>>();
    assert_eq!(files.len(),1,"{} / {value}",s.status);
    let name=&files[0];
    let link=format!("![[{name}]]");
    assert_eq!(value.as_ref(),paste_text.replace("фото",&link));
    assert_eq!(s.v.image_bytes(name).unwrap(),clipboard_png());
    if t.e.read(cx).selected_range()!=(0..0){
        t.e.update(cx,|ed,cx|ed.set_selected_range(0..0,cx));
        return false;
    }
    if t.live.1.pictures.areas.borrow().len()!=1{return false}
    let painted=t.live.1.inline.borrow()[0].painted.get().unwrap();
    assert_eq!(painted.size,gpui::size(gpui::px(48.),gpui::px(24.)));
    assert!(s.sync(w,cx));
    assert_eq!(fs::read_to_string(dir.join("Вставка.md")).unwrap(),paste_raw.replace("фото",&link));
    w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
 }
 645|647=>{
    let e=&s.tabs[s.active].e;
    assert_eq!(e.read(cx).value().as_ref(),paste_text);
    assert!(s.sync(w,cx));
    assert_eq!(fs::read_to_string(dir.join("Вставка.md")).unwrap(),paste_raw);
    if phase==645{
        w.on_next_frame(move|w,cx|key("ctrl-y",w,cx));
    }else{
        s.workspace.live=false;
        s.workspace.links.markdown=true;
        let at=paste_text.len();
        s.tabs[s.active].e.update(cx,|e,cx|e.set_selected_range(at..at,cx));
        w.on_next_frame(move|w,cx|key("ctrl-v",w,cx));
    }
 }
 648=>{
    let t=&s.tabs[s.active];
    let value=t.e.read(cx).value();
    if value.as_ref()==paste_text && waiting<8{return false}
    let raw=value.strip_prefix(paste_text).unwrap();
    assert!(raw.starts_with("![") && raw.contains("%20"),"{value} / {}",s.status);
    let pic=s.v.picture(&t.n.path,raw).unwrap().unwrap();
    assert_eq!(s.v.image_bytes(&pic.path).unwrap(),clipboard_png());
    assert!(s.sync(w,cx));
    assert_eq!(fs::read_to_string(dir.join("Вставка.md")).unwrap(),format!("{paste_raw}{raw}"));
    super::live_table::TEST_CLIP.with_borrow_mut(|v|*v=None);
    s.workspace.live=true;
    s.workspace.links=Default::default();
    eprintln!("Image paste focus guard, Live Preview, undo redo, source Markdown and BOM CRLF OK");
 }
 _=>unreachable!()
 }
 phase+=1;cx.notify();return false;
 }
 #[cfg(windows)]
 if (649..=679).contains(&phase){
    let dir=lab.path().join("marks");
    let path="План.md";
    let moved="Папка/Внутри/Итог.md";
    let raw="# Обзор\n## Раздел\nПервый\n## Раздел\nТочныйЗапрос ^line";
    let graph_state=||vault::GraphState{groups:vec![vault::graph::Group{query:"План".into(),color:0xf5bd6b},vault::graph::Group{query:"Другой".into(),color:0x68dccc}],panel_open:Some(false),tab_pinned:false,follow_note:false,follow_editor:None,highlight:Default::default(),
        active:true,options:vault::graph::Options{query:"План".into(),tags:true,attachments:true,..Default::default()},
        colors:String::new(),sections:[true,true,false,true],zoom:1.75,pan:[-30.,16.],arrows:true,radius:1.25,thickness:2.,fade:1.
    };
    let graph_mark=||vault::Bookmark::Graph(graph_state().try_into().unwrap());
    let folder=vault::Bookmark::Folder("Папка/Внутри/".into());
    let search=vault::Bookmark::Search{term:"ТочныйЗапрос".into(),case_sensitive:true};
    let heading=vault::Bookmark::heading(path,raw,4).unwrap();
    let block=vault::Bookmark::block(path,raw,4).unwrap();
    match phase{
        649=>{
            fs::create_dir_all(dir.join("Папка/Внутри")).unwrap();
            fs::write(dir.join(path),raw).unwrap();
            fs::write(dir.join("Другой.md"),"точныйзапрос").unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
            s.edit_note(path.into(),w,cx);
            s.action(Cmd::Jump(4),w,cx);
            for cmd in [Cmd::Bookmark,Cmd::MarkCursor(false),Cmd::MarkCursor(true),Cmd::ToggleMark(folder.clone())]{
                s.action(cmd,w,cx);
                assert!(s.mark_edit.is_some());
                s.action(Cmd::ManageMark(super::mark_edit::Action::Apply),w,cx);
            }
            s.case_sensitive=true;
            s.q.update(cx,|q,cx|q.set_value("ТочныйЗапрос",w,cx));
            s.action(Cmd::SearchPanel(super::search_panel::Action::Bookmark),w,cx);
            s.action(Cmd::ManageMark(super::mark_edit::Action::Apply),w,cx);
            let settings=s.v.workspace().unwrap();
            assert!(settings.bookmarks.contains(path));
            assert_eq!(settings.targets,std::collections::BTreeSet::from([heading,block,search,folder]));
            s.action(Cmd::Clear,w,cx);
            s.case_sensitive=false;
        }
        650=>{
            s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
            s.edit_note("Другой.md".into(),w,cx);
            s.right=false;
            s.bookmarks=false;
            MARK_POINT.with(|p|p.set(None));
            s.action(Cmd::Bookmarks,w,cx);
        }
        651=>{
            let Some(point)=MARK_POINT.with(|p|p.get()) else{return false};
            w.on_next_frame(move|w,cx|live_click(point,false,w,cx));
        }
        652=>{
            let t=&s.tabs[s.active];
            assert_eq!(t.n.path,path);
            assert_eq!(t.e.read(cx).cursor_position().line,3);
            s.action(Cmd::VisitMark(block),w,cx);
            assert_eq!(s.tabs[s.active].e.read(cx).cursor_position().line,4);
            s.action(Cmd::VisitMark(search),w,cx);
            assert!(s.left && !s.bookmarks && s.case_sensitive);
            assert_eq!(s.term,"ТочныйЗапрос");
        }
        653=>{
            let Some(r)=&s.results else{return false};
            assert_eq!(r.paths,[path]);
            s.collapsed.extend(["Папка/".into(),"Папка/Внутри/".into()]);
            s.action(Cmd::VisitMark(folder),w,cx);
        }
        654=>{
            if s.paths.is_empty(){return false}
            assert_eq!(s.paths.as_slice(),["Папка/","Папка/Внутри/","Другой.md",path]);
            assert_eq!(s.offset,0);
            assert!(s.term.is_empty() && s.collapsed.is_empty());
            s.action(Cmd::Rename,w,cx);
            s.rename.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("Папка/Внутри/Итог",w,cx));
            s.action(Cmd::PlanMove,w,cx);
            phase=715;return false
        }
        655=>{
            let saved=s.v.workspace().unwrap();
            assert!(saved.bookmarks.contains(moved),"{}",s.status);
            assert!(saved.targets.contains(&vault::Bookmark::heading(moved,raw,4).unwrap()));
            let target=vault::Bookmark::block(moved,raw,4).unwrap();
            assert!(saved.targets.contains(&target));
            s.edit_note("Другой.md".into(),w,cx);
            s.action(Cmd::VisitMark(target),w,cx);
            assert_eq!(s.tabs[s.active].n.path,moved);
            assert_eq!(s.tabs[s.active].e.read(cx).cursor_position().line,4);
            s.action(Cmd::UndoMove,w,cx);
        }
        656=>{
            let saved=s.v.workspace().unwrap();
            assert!(saved.bookmarks.contains(path));
            assert_eq!(saved.targets,std::collections::BTreeSet::from([heading.clone(),block.clone(),search.clone(),folder.clone()]));
            assert_eq!(fs::read_to_string(dir.join(path)).unwrap(),raw);
            s.action(Cmd::Bookmarks,w,cx);
            assert!(s.bookmarks);
            s.change_setting(super::settings::Setting::Bookmarks,w,cx).unwrap();
            assert!(!s.bookmarks && !s.enabled(&Cmd::Bookmarks));
            s.action(Cmd::Bookmarks,w,cx);
            s.action(Cmd::Bookmark,w,cx);
            s.action(Cmd::ToggleMark(block.clone()),w,cx);
            assert!(!s.bookmarks);
            s.change_setting(super::settings::Setting::Bookmarks,w,cx).unwrap();
            assert_eq!(s.v.workspace().unwrap(),saved);
            for item in [heading,block,search,folder]{s.action(Cmd::ManageMark(super::mark_edit::Action::Remove(vault::MarkItem::Target(item))),w,cx);}
            s.action(Cmd::ManageMark(super::mark_edit::Action::Remove(vault::MarkItem::File(path.into()))),w,cx);
        }
        657=>{
            let saved=vault::Vault::open(&dir).unwrap().workspace().unwrap();
            assert!(saved.targets.is_empty() && saved.bookmarks.is_empty());
            assert_eq!(fs::read_to_string(dir.join(path)).unwrap(),raw);
            assert!(!dir.join(".obsidian").exists());
            eprintln!("Bookmarks reopen, heading click, block, exact search, folder, move undo and removal OK");
            s.action(Cmd::Graph(true),w,cx);
            assert!(!s.enabled(&Cmd::Bookmark));
            s.action(Cmd::Bookmark,w,cx);
            assert!(s.v.workspace().unwrap().targets.is_empty());
            s.leave_graph();
            s.graph_tab=None;
            s.left=false;s.right=false;
            MARK_GRAPH.with(|p|p.set(None));
            s.restore_graph(vault::GraphState{groups:vec![],colors:"План,Другой".into(), panel_open:None, ..graph_state()},w,cx);
        }
        658=>{
            if s.graph.as_ref().unwrap().index.is_none(){return false}
            assert!(s.enabled(&Cmd::Bookmark));
            let Some(pos)=MARK_GRAPH.with(|p|p.get())else{return false};
            w.on_next_frame(move|w,cx|live_button(pos,false,gpui::MouseButton::Right,w,cx));
            phase=674;return false
        }
        674=>{w.on_next_frame(move|w,cx|key("down",w,cx));}
        677=>menu_from_end(w,2),
        675|678=>{w.on_next_frame(move|w,cx|key("enter",w,cx));}
        676=>{
            assert!(s.mark_edit.is_some());
            s.action(Cmd::ManageMark(super::mark_edit::Action::Apply),w,cx);
            let saved=vault::Vault::open(&dir).unwrap().workspace().unwrap();
            assert!(saved.targets.contains(&graph_mark()),"{}",s.status);
            s.action(Cmd::GraphControl(super::graph::Control::Fit),w,cx);
            assert_ne!(s.graph.as_ref().unwrap().state(true,cx),graph_state());
            s.edit_note(path.into(),w,cx);
            s.left=false;s.right=false;
            WEB_MARK.with(|p|p.set(None));
            server=web_sample();
            phase=658;
            s.open_web(&format!("{server}/jump"),w,cx);
            assert_eq!(s.web.active,Some(0),"{}",s.status);
        }
        659=>{
            if !s.web.items[0].loaded{return false}
            assert_eq!(s.web.items[0].url,format!("{server}/demo"));
            let Some(point)=WEB_MARK.with(|p|p.get())else{return false};
            w.on_next_frame(move|w,cx|live_click(point,false,w,cx));
        }
        660=>{
            assert!(s.mark_edit.is_some());
            s.action(Cmd::ManageMark(super::mark_edit::Action::Apply),w,cx);
            let link=vault::Bookmark::Link(format!("{server}/demo"));
            assert!(s.v.workspace().unwrap().targets.contains(&link),"{}",s.status);
            assert_eq!(s.web.active,Some(0));
            s.action(Cmd::MarkTabs,w,cx);
            s.action(Cmd::ManageMark(super::mark_edit::Action::Apply),w,cx);
            let saved=s.v.workspace().unwrap();
            assert_eq!(saved.bookmarks,std::collections::BTreeSet::from([path.into(),"Другой.md".into()]));
            assert_eq!(saved.targets.len(),3);
            s.action(Cmd::MarkTabs,w,cx);
            assert_eq!(saved,s.v.workspace().unwrap());
            s.action(Cmd::Close,w,cx);
            s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
            assert!(s.web.items.is_empty());
            s.action(Cmd::VisitMark(link),w,cx);
            assert_eq!(s.web.active,Some(0),"{}",s.status);
        }
        661=>{
            let page=&s.web.items[0];
            if !page.loaded || !page.visible(){return false}
            assert_eq!(page.url,format!("{server}/demo"));
            let mark=s.workspace.targets.get(&graph_mark()).unwrap().clone();
            s.action(Cmd::VisitMark(mark),w,cx);
        }
        662=>{
            let g=s.graph.as_ref().unwrap();
            if g.index.is_none(){return false}
            assert!(s.graph_tab.is_none() && s.web.active.is_none() && !s.web.items[0].visible());
            assert_eq!(g.state(true,cx),vault::GraphState{panel_open:Some(s.right),..graph_state()});
            assert!(!g.layout.nodes.is_empty());
            s.action(Cmd::Bookmark,w,cx);
            assert_eq!(s.mark_edit.as_ref().unwrap().key,Some(vault::MarkItem::Target(graph_mark())));
            s.action(Cmd::ManageMark(super::mark_edit::Action::Remove(vault::MarkItem::Target(graph_mark()))),w,cx);
            assert!(!s.v.workspace().unwrap().targets.contains(&graph_mark()));
            s.change_setting(super::settings::Setting::Web,w,cx).unwrap();
        }
        663=>{
            let link=vault::Bookmark::Link(format!("{server}/demo"));
            s.action(Cmd::VisitMark(link.clone()),w,cx);
            assert!(s.web.items.is_empty());
            assert!(s.v.workspace().unwrap().targets.contains(&link));
            s.change_setting(super::settings::Setting::Web,w,cx).unwrap();
            s.action(Cmd::ManageMark(super::mark_edit::Action::Remove(vault::MarkItem::Target(link))),w,cx);
            s.edit_note(path.into(),w,cx);
        }
        664=>{
            let old=s.workspace.clone();
            let mut other=old.clone();
            other.numbers = !old.numbers;
            s.v.save_workspace(&old,&other).unwrap();
            s.action(Cmd::Bookmark,w,cx);
            s.action(Cmd::ManageMark(super::mark_edit::Action::Apply),w,cx);
            assert!(s.mark_edit.as_ref().unwrap().error.contains("другом окне"));
            s.action(Cmd::ManageMark(super::mark_edit::Action::Cancel),w,cx);
            assert!(s.status.contains("другом окне"),"{}",s.status);
            assert_eq!(s.workspace,old);
            assert_eq!(s.v.workspace().unwrap(),other);
            s.v.save_workspace(&other,&old).unwrap();
        }
        665=>{
            assert_eq!(fs::read_to_string(dir.join(path)).unwrap(),raw);
            assert!(!dir.join(".obsidian").exists());
            eprintln!("Bookmark graph filters, web redirect button, tab batch, reopen and stale writer OK");
            s.action(Cmd::NewMarkGroup,w,cx);
            let name=&s.mark_edit.as_ref().unwrap().input;
            name.update(cx,|q,cx|q.set_value("Проекты",w,cx));
            MARK_GROUP.with(|p|p.set(None));
            MARK_FILE.with(|p|p.set(None));
            w.on_next_frame(move|w,cx|key("enter",w,cx));
        }
        666=>{
            assert!(s.mark_edit.is_none(),"{}",s.status);
            let Some(from)=MARK_FILE.with(|p|p.get())else{return false};
            let Some(to)=MARK_GROUP.with(|p|p.get())else{return false};
            assert!(from.y>to.y);
            w.on_next_frame(move|w,cx|{
                use gpui::{MouseButton,MouseDownEvent,MouseMoveEvent,MouseUpEvent,PlatformInput};
                let button=MouseButton::Left;
                w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:from,pressed_button:None,modifiers:Default::default()}),cx);
                w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position:from,click_count:1,modifiers:Default::default(),first_mouse:false}),cx);
                for position in [from+(to-from)*0.45,to]{
                    w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:Some(button),modifiers:Default::default()}),cx);
                }
                w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position:to,click_count:1,modifiers:Default::default()}),cx);
            });
        }
        667=>{
            let rows=s.v.workspace().unwrap().mark_rows();
            assert_eq!(rows[0].title,"Проекты");
            assert_eq!(rows[1].item,vault::MarkItem::File(path.into()),"{rows:?} / {}",s.status);
            assert_eq!(rows[1].depth,1);
            let point=MARK_FILE.with(|p|p.get().unwrap());
            w.on_next_frame(move|w,cx|live_button(point,false,gpui::MouseButton::Right,w,cx));
            phase=677;return false;
        }
        679=>{
            phase=667;
            assert!(s.mark_edit.as_ref().unwrap().input.read(cx).focus_handle(cx).is_focused(w));
            s.mark_edit.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("Первая задача",w,cx));
            w.on_next_frame(move|w,cx|key("enter",w,cx));
        }
        668=>{
            let rows=s.workspace.mark_rows();
            assert_eq!(rows[1].title,"Первая задача");
            let pos=MARK_GROUP.with(|p|p.get().unwrap());
            w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
        }
        669=>{
            let saved=vault::Vault::open(&dir).unwrap().workspace().unwrap();
            assert!(saved.mark_rows()[0].folded);
            s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
            s.action(Cmd::Bookmarks,w,cx);
            assert_eq!(s.workspace.mark_rows(),saved.mark_rows());
            s.action(Cmd::ManageMark(super::mark_edit::Action::Remove(saved.mark_rows()[0].item.clone())),w,cx);
            w.on_next_frame(move|w,cx|key("escape",w,cx));
        }
        670=>{
            assert!(s.mark_edit.is_none());
            assert!(s.workspace.bookmarks.contains(path));
            let rows=s.workspace.mark_rows();
            s.action(Cmd::ManageMark(super::mark_edit::Action::Remove(rows[0].item.clone())),w,cx);
        }
        671=>{
            assert!(s.mark_edit.as_ref().unwrap().removing);
            s.action(Cmd::ManageMark(super::mark_edit::Action::Apply),w,cx);
        }
        672=>{
            let saved=s.v.workspace().unwrap();
            assert!(!saved.bookmarks.contains(path));
            assert!(saved.bookmarks.contains("Другой.md"));
            assert!(!saved.mark_rows().iter().any(|r|r.item.group()));
            assert_eq!(fs::read_to_string(dir.join(path)).unwrap(),raw);
            s.action(Cmd::NewMarkGroup,w,cx);
            w.on_next_frame(move|w,cx|key("escape",w,cx));
        }
        673=>{
            assert!(s.mark_edit.is_none());
            assert!(!s.v.workspace().unwrap().mark_rows().iter().any(|r|r.item.group()));
            eprintln!("Bookmark group Enter, file drag, label, collapse, reopen, cancel and delete OK");
            phase=680;return false;
        }
        _=>unreachable!()
    }
    phase+=1;cx.notify();return false;
 }
 #[cfg(windows)]
 if (680..=698).contains(&phase){
    use super::mark_edit::Action;
    use gpui::{Modifiers,MouseButton};
    use vault::MarkItem;
    let dir=lab.path().join("tree-marks");
    let names=["A.md","B.svg","C.md","D.md","E.md"];
    let point=|i|TREE_POINTS.with_borrow(|p|p.get(&i).copied());
    let selected=|slice:&[&str]|slice.iter().map(|n|n.to_string()).collect::<std::collections::BTreeSet<_>>();
    match phase{
        680=>{
            fs::create_dir_all(&dir).unwrap();
            for name in names{fs::write(dir.join(name),if name=="B.svg"{RESTART_SVG}else{name}).unwrap();}
            s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
            s.edit_note("E.md".into(),w,cx);
            s.left=true;s.right=false;
            s.action(Cmd::NewMarkGroup,w,cx);
            s.mark_edit.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("Общее",w,cx));
            s.action(Cmd::ManageMark(Action::Apply),w,cx);
            s.action(Cmd::Bookmarks,w,cx);
            s.action(Cmd::Clear,w,cx);
            s.focus_document(w,cx);
            TREE_POINTS.with_borrow_mut(|p|p.clear());
        }
        681..=684=>{
            if s.paths.len()!=5{return false}
            assert_eq!(s.paths.as_slice(),names);
            assert_eq!(s.tabs[s.active].n.path,"E.md");
            let (id,button,modifiers)=match phase{
                681=>(100,MouseButton::Left,Modifiers{alt:true,..Default::default()}),
                682=>{
                    assert_eq!(s.selection.files,selected(&["A.md"]));
                    (102,MouseButton::Left,Modifiers{shift:true,..Default::default()})
                }
                683=>{
                    assert_eq!(s.selection.files,selected(&names[..3]));
                    (104,MouseButton::Left,Modifiers{alt:true,..Default::default()})
                }
                _=>{
                    assert_eq!(s.selection.files,selected(&["A.md","B.svg","C.md","E.md"]));
                    (101,MouseButton::Right,Modifiers::default())
                }
            };
            let Some(pos)=point(id)else{return false};
            w.on_next_frame(move|w,cx|click_modifiers(pos,button,modifiers,w,cx));
        }
        685=>menu_from_end(w,2+usize::from(s.enabled(&Cmd::MoveTreeFiles))),
        686=>w.on_next_frame(move|w,cx|key("enter",w,cx)),
        687=>{
            assert!(s.v.workspace().unwrap().bookmarks.is_empty());
            let e=s.mark_edit.as_ref().unwrap();
            assert_eq!(e.items.len(),4);
            let Some(pos)=point(80050)else{return false};
            w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
        }
        688=>{
            assert_eq!(s.mark_edit.as_ref().unwrap().parent,Some(1));
            w.on_next_frame(move|w,cx|key("escape",w,cx));
            phase=697;return false;
        }
        697=>{
            assert!(s.mark_edit.is_none());
            phase=689;return false;
        }
        689=>{
            if s.mark_edit.is_none(){
                assert!(s.v.workspace().unwrap().bookmarks.is_empty());
                assert_eq!(s.selection.files.len(),4);
                s.action(Cmd::MarkSelection,w,cx);
                fs::rename(dir.join("E.md"),dir.join("Временно.md")).unwrap();
                s.action(Cmd::ManageMark(Action::Apply),w,cx);
                assert!(!s.mark_edit.as_ref().unwrap().error.is_empty());
                assert!(s.v.workspace().unwrap().bookmarks.is_empty());
                fs::rename(dir.join("Временно.md"),dir.join("E.md")).unwrap();
                s.action(Cmd::ManageMark(Action::Cancel),w,cx);
                TREE_POINTS.with_borrow_mut(|p|p.clear());
                s.action(Cmd::MarkSelection,w,cx);
                return false;
            }
            let Some(pos)=point(80050)else{return false};
            w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
        }
        690=>{
            assert_eq!(s.mark_edit.as_ref().unwrap().parent,Some(1));
            let pos=point(80044).unwrap();
            w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
        }
        691=>{
            assert!(s.selection.files.is_empty() && s.mark_edit.is_none(),"{}",s.status);
            let saved=vault::Vault::open(&dir).unwrap().workspace().unwrap();
            assert_eq!(saved.bookmarks,selected(&["A.md","B.svg","C.md","E.md"]));
            assert!(saved.mark_rows()[1..].iter().all(|r|r.depth==1));
            s.action(Cmd::MarkFile("C.md".into()),w,cx);
            let e=s.mark_edit.as_ref().unwrap();
            assert_eq!(e.parent,Some(1));
            e.input.update(cx,|q,cx|q.set_value("Подпись",w,cx));
            w.on_next_frame(move|w,cx|key("up",w,cx));
            phase=698;return false;
        }
        698=>{
            assert_eq!(s.mark_edit.as_ref().unwrap().parent,None);
            w.on_next_frame(move|w,cx|key("enter",w,cx));
            phase=692;return false;
        }
        692=>{
            let saved=s.v.workspace().unwrap();
            let rows=saved.mark_rows();
            assert_eq!(rows.last().unwrap().title,"Подпись");
            assert_eq!(rows.last().unwrap().depth,0);
            s.place_marks(vec![MarkItem::File("A.md".into()),MarkItem::File("D.md".into())],w,cx);
            assert_eq!(s.mark_edit.as_ref().unwrap().items,[MarkItem::File("D.md".into())]);
            fs::rename(dir.join("D.md"),dir.join("Moved.md")).unwrap();
            s.action(Cmd::ManageMark(Action::Apply),w,cx);
            assert!(!s.mark_edit.as_ref().unwrap().error.is_empty());
            assert_eq!(s.v.workspace().unwrap(),saved);
            fs::rename(dir.join("Moved.md"),dir.join("D.md")).unwrap();
            s.action(Cmd::ManageMark(Action::Cancel),w,cx);
            s.action(Cmd::MarkFile("D.md".into()),w,cx);
        }
        693=>{
            let e=s.mark_edit.as_ref().unwrap();
            e.input.update(cx,|q,cx|q.set_value("Четвёртая",w,cx));
            w.on_next_frame(move|w,cx|key("down",w,cx));
        }
        694=>{
            assert_eq!(s.mark_edit.as_ref().unwrap().parent,Some(1));
            w.on_next_frame(move|w,cx|key("enter",w,cx));
        }
        695=>{
            let saved=vault::Vault::open(&dir).unwrap().workspace().unwrap();
            let rows=saved.mark_rows();
            assert_eq!(rows.len(),6);
            assert_eq!(rows[4].item,MarkItem::File("D.md".into()));
            assert_eq!(rows[4].title,"Четвёртая");
            assert_eq!(rows[4].depth,1);
            assert_eq!(rows[5].title,"Подпись");
            s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
            assert_eq!(s.workspace,saved);
        }
        696=>{
            assert!(s.selection.files.is_empty());
            for name in names{assert_eq!(fs::read_to_string(dir.join(name)).unwrap(),if name=="B.svg"{RESTART_SVG}else{name});}
            assert!(!dir.join(".obsidian").exists());
            eprintln!("Tree Alt Shift selection, batch menu, group dialog, cancel, stale file and titles OK");
            phase=699;return false;
        }
        _=>unreachable!()
    }
    phase+=1;cx.notify();return false;
 }
 #[cfg(windows)]
 if (699..=711).contains(&phase){
    let dir=lab.path().join("move-files");
    match phase{
        699=>{
            let images=lab.path().join("only-images");
            fs::create_dir_all(images.join("A")).unwrap();
            fs::write(images.join("A/Icon.svg"),RESTART_SVG).unwrap();
            s.enter_vault(vault::Vault::open(&images).unwrap(),w,cx);
            assert!(s.tabs.is_empty() && s.zoom.is_none());
            s.action(Cmd::Open("A/Icon.svg".into()),w,cx);
            assert_eq!(s.zoom.as_deref(),Some("A/Icon.svg"));
            fs::create_dir_all(dir.join("A")).unwrap();
            fs::write(dir.join("A/Note.md"),"note").unwrap();
            fs::write(dir.join("A/Icon.svg"),RESTART_SVG).unwrap();
            fs::write(dir.join("Index.md"),"[[A/Note]] ![[A/Icon.svg]]").unwrap();
            fs::write(dir.join("Z.MD"),"closed").unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
            assert!(s.zoom.is_none());
            assert_eq!(s.tabs[s.active].n.path,"A/Note.md");
            s.edit_note("Index.md".into(),w,cx);
            s.edit_note("A/Note.md".into(),w,cx);
            s.left=true;s.right=false;
            s.action(Cmd::Clear,w,cx);
            s.organize_marks(vault::MarkChange::Place{items:vec![vault::MarkItem::File("A/Icon.svg".into())],parent:None,title:String::new()},cx);
            s.focus_document(w,cx);
            TREE_POINTS.with_borrow_mut(|p|p.clear());
        }
        700=>{
            if waiting==0{TREE_POINTS.with_borrow_mut(|p|p.clear());cx.notify();return false}
            let Some(i)=s.paths.iter().position(|p|p=="A/")else{return false};assert_eq!(i,0);
            let Some(pos)=TREE_POINTS.with_borrow(|p|p.get(&(100+i)).copied())else{return false};
            w.on_next_frame(move|w,cx|live_button(pos,false,gpui::MouseButton::Right,w,cx));
        }
        701=>{},
        702=>menu_from_end(w,3),
        703=>w.on_next_frame(move|w,cx|key("enter",w,cx)),
        704=>{
            let r=s.rename.as_ref().unwrap_or_else(||panic!("menu {} marks {} left {} paths {:?}",s.status,s.mark_edit.is_some(),s.left,s.paths));
            assert_eq!(r.source,"A/");
            r.input.update(cx,|q,cx|q.set_value("Archive",w,cx));
            w.on_next_frame(move|w,cx|key("enter",w,cx));
        }
        705=>{
            if s.rename.as_ref().is_some_and(|r|r.plan.is_none()) && waiting<20{return false}
            assert_eq!(s.rename.as_ref().and_then(|r|r.plan.as_ref()).map(|p|p.count()),Some(2),"{}",s.status);
            s.action(Cmd::ApplyMove(vault::LinkPolicy::Once),w,cx);
        }
        706=>{
            assert_eq!(s.tabs[s.active].n.path,"Archive/Note.md","{}",s.status);
            assert!(s.v.workspace().unwrap().bookmarks.contains("Archive/Icon.svg"),"{}",s.status);
            assert_eq!(s.v.read("Index.md").unwrap().text,"[[Archive/Note]] ![[Archive/Icon.svg]]");
            s.action(Cmd::UndoMove,w,cx);
        }
        707=>{
            assert_eq!(s.tabs[s.active].n.path,"A/Note.md","{}",s.status);
            s.v.set_auto_links(true).unwrap();
            s.action(Cmd::RenameEntry("A/Icon.svg".into()),w,cx);
            s.rename.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("./Cancelled.svg",w,cx));
            s.action(Cmd::PlanMove,w,cx);
            s.action(Cmd::Cancel,w,cx);
            s.action(Cmd::RenameEntry("A/Icon.svg".into()),w,cx);
            s.rename.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("./Stale.svg",w,cx));
            s.action(Cmd::PlanMove,w,cx);
            s.rename.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("./Image.svg",w,cx));
            phase=710;return false;
        }
        710=>{
            if !s.status.starts_with("Имя изменилось") && waiting<20{return false}
            assert!(s.status.starts_with("Имя изменилось"),"{}",s.status);
            assert!(!dir.join("Cancelled.svg").exists() && !dir.join("Stale.svg").exists());
            assert!(dir.join("A/Icon.svg").exists());
            s.v.set_auto_links(false).unwrap();
            s.action(Cmd::PlanMove,w,cx);
        }
        711=>{
            if s.rename.as_ref().is_some_and(|r|r.plan.is_none()) && waiting<20{return false}
            assert_eq!(s.rename.as_ref().unwrap().plan.as_ref().unwrap().to(),"Image.svg");
            s.action(Cmd::ApplyMove(vault::LinkPolicy::Once),w,cx);
            phase=708;return false;
        }
        708=>{
            assert_eq!(fs::read_to_string(dir.join("Image.svg")).unwrap(),RESTART_SVG);
            assert!(s.v.workspace().unwrap().bookmarks.contains("Image.svg"));
            assert_eq!(s.v.read("Index.md").unwrap().text,"[[A/Note]] ![[Image.svg]]");
            s.action(Cmd::UndoMove,w,cx);
        }
        709=>{
            assert_eq!(s.v.read("Index.md").unwrap().text,"[[A/Note]] ![[A/Icon.svg]]");
            assert!(s.v.workspace().unwrap().bookmarks.contains("A/Icon.svg"));
            assert!(!dir.join(".obsidian").exists());
            eprintln!("First folder menu, explicit image preview, async cancellation, attachment move, tabs, links, bookmarks and undo OK");
            phase=725;return false;
        }
        _=>unreachable!()
    }
    phase+=1;cx.notify();return false;
 }
 #[cfg(windows)]
 if (725..=735).contains(&phase){
    let dir=lab.path().join("move-files");
    let screen=w.display(cx).unwrap().id();
    match phase{
        725=>{
            assert_eq!(s.tabs[s.active].n.path,"A/Note.md");
            s.action(Cmd::Popout,w,cx);
        }
        726=>{
            let t=&s.tabs[s.active];
            let Some(handle)=t.popout else{return false};
            let editor=t.e.clone();
            handle.update(cx,|_,other,cx|{
                assert_eq!(other.display(cx).unwrap().id(),screen);
                editor.update(cx,|e,cx|{
                    e.set_selected_range(0..0,cx);
                    e.insert("[[A/Note]] ",other,cx);
                    e.set_selected_range(11..15,cx);
                });
            }).unwrap();
            assert!(s.sync(w,cx));
            s.action(Cmd::Rename,w,cx);
            s.rename.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("note",w,cx));
            s.action(Cmd::PlanMove,w,cx);
        }
        727|730|733=>{
            let plan=s.rename.as_ref().unwrap().plan.as_ref().unwrap_or_else(||panic!("no plan at {phase} {}",s.status));
            assert_eq!(plan.count(),if phase==730{3}else if phase==733{1}else{2},"{:?}",plan.details());
            s.action(Cmd::ApplyMove(vault::LinkPolicy::Once),w,cx);
            assert!(s.move_progress.is_some());
        }
        728|729|731|732|734=>{
            let (folder,name,icon)=match phase{
                728=>("A","note","Icon.svg"),
                731=>("a","Note","Icon.svg"),
                734=>("A","Note","icon.svg"),
                _=>("A","Note","Icon.svg")
            };
            let path=format!("{folder}/{name}.md");
            let t=&s.tabs[s.active];
            assert_eq!(t.n.path,path,"{}",s.status);
            let handle=t.popout.unwrap();
            let editor=t.e.clone();
            let expected=format!("[[{folder}/{name}]] note");
            assert_eq!(t.n.text,expected);
            assert_eq!(editor.read(cx).value().as_ref(),expected);
            assert_eq!(editor.read(cx).selected_range(),11..15);
            let ready=handle.update(cx,|_,other,cx|{
                assert_eq!(other.display(cx).unwrap().id(),screen);
                use raw_window_handle::{HasWindowHandle,RawWindowHandle};
                use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW;
                let RawWindowHandle::Win32(native)=HasWindowHandle::window_handle(&*other).unwrap().as_raw()else{unreachable!()};
                let mut title=[0u16;256];
                // GPUI window_title only reports titles on macOS. Read our own test HWND.
                let count=unsafe{GetWindowTextW(native.hwnd.get() as _,title.as_mut_ptr(),title.len() as i32)};
                let actual=String::from_utf16(&title[..count as usize]).unwrap();
                let focused=editor.read(cx).focus_handle(cx).is_focused(other);
                if waiting>=8{eprintln!("Popout {actual:?} expected {path}, focused {focused}")}
                actual==format!("{path} — CheKakObs") && focused
            }).unwrap();
            if !ready && waiting<8{return false}
            assert!(ready,"popout title/focus at {phase}");
            let link=format!("[[{folder}/{name}]] ![[{folder}/{icon}]]");
            let index=s.tabs.iter().find(|t|t.n.path=="Index.md").unwrap();
            assert_eq!(index.e.read(cx).value().as_ref(),link);
            assert_eq!(fs::read_to_string(dir.join("Index.md")).unwrap(),link);
            assert!(s.v.workspace().unwrap().bookmarks.contains(&format!("{folder}/{icon}")));
            match phase{
                729|732=>{
                    let (from,to)=if phase==729{("A/","a")}else{("A/Icon.svg","icon.svg")};
                    s.action(Cmd::RenameEntry(from.into()),w,cx);
                    s.rename.as_ref().unwrap().input.update(cx,|q,cx|q.set_value(to,w,cx));
                    s.action(Cmd::PlanMove,w,cx);
                }
                734=>{
                    handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|{
                        editor.update(cx,|e,cx|{
                            e.set_selected_range(0..0,cx);
                            e.insert("local ",other,cx)
                        });
                        key("ctrl-w",other,cx);
                    })).unwrap();
                }
                _=>s.action(Cmd::UndoMove,w,cx)
            }
        }
        735=>{
            if s.tabs[s.active].popout.is_some(){return false}
            assert_eq!(fs::read_to_string(dir.join("A/Note.md")).unwrap(),"local [[A/Note]] note");
            assert!(s.save_session(w,cx));
            assert!(!dir.join(".obsidian").exists());
            eprintln!("Case-only note, folder and attachment, detached editor title, focus, selection and save OK");
            TREE_POINTS.with_borrow_mut(|p|p.clear());
            phase=736;cx.notify();return false
        }
        _=>unreachable!()
    }
    phase+=1;cx.notify();return false;
 }
 #[cfg(windows)]
 if (736..=743).contains(&phase){
    let dir=lab.path().join("move-files");
    assert_eq!(s.tabs[s.active].n.path,"A/Note.md");
    assert_eq!(s.tabs.len(),2);
    match phase{
        736=>{
            let Some(i)=s.paths.iter().position(|p|p=="Z.MD")else{return false};
            let Some(pos)=TREE_POINTS.with_borrow(|p|p.get(&(100+i)).copied())else{return false};
            w.on_next_frame(move|w,cx|live_button(pos,false,gpui::MouseButton::Right,w,cx));
        }
        737=>{
            let after=1+usize::from(s.tree_history_available("Z.MD"))
                +2*usize::from(s.tree_note_write_available("Z.MD"))
                +1+usize::from(s.workspace.publish)+usize::from(s.workspace.composer);
            menu_from_end(w,after+1);
        }
        738=>{},
        739=>w.on_next_frame(move|w,cx|key("enter",w,cx)),
        740=>{
            let r=s.rename.as_ref().unwrap();
            assert_eq!(r.source,"Z.MD");
            assert_eq!(r.input.read(cx).value().as_ref(),"Z");
            r.input.update(cx,|q,cx|q.set_value("z",w,cx));
            w.on_next_frame(move|w,cx|key("enter",w,cx));
        }
        741=>{
            assert_eq!(s.rename.as_ref().unwrap().plan.as_ref().unwrap().to(),"z.MD");
            s.action(Cmd::ApplyMove(vault::LinkPolicy::Once),w,cx);
        }
        742=>{
            assert!(s.v.contains_note("z.MD")&&!s.v.contains_note("Z.MD"));
            assert_eq!(s.v.read("z.MD").unwrap().text,"closed");
            s.action(Cmd::UndoMove,w,cx);
        }
        743=>{
            assert!(s.v.contains_note("Z.MD")&&!s.v.contains_note("z.MD"));
            assert_eq!(fs::read_to_string(dir.join("Z.MD")).unwrap(),"closed");
            eprintln!("Closed Markdown context menu rename, extension, active tab and undo OK");
            phase=744;return false
        }
        _=>unreachable!()
    }
    phase+=1;cx.notify();return false;
 }
 #[cfg(windows)]
 if (744..=751).contains(&phase){
    use gpui::{Modifiers,MouseButton};
    let dir=lab.path().join("batch");
    let index="[A](A.md) ![](B.svg)";
    let point=|path:&str|{let i=s.paths.iter().position(|p|p==path)?; TREE_POINTS.with_borrow(|p|p.get(&(100+i)).copied())};
    match phase{
        744=>{
            fs::create_dir_all(dir.join("Dest")).unwrap();
            fs::write(dir.join("A.md"),"[home](C.md)").unwrap();
            fs::write(dir.join("B.svg"),RESTART_SVG).unwrap();
            fs::write(dir.join("C.md"),index).unwrap();
            fs::write(dir.join("D.md"),"closed").unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
            s.edit_note("C.md".into(),w,cx);
            s.edit_note("A.md".into(),w,cx);
            s.left=true;s.right=false;
            s.action(Cmd::Clear,w,cx);
            s.organize_marks(vault::MarkChange::Place{items:vec![vault::MarkItem::File("A.md".into()),vault::MarkItem::File("B.svg".into())],parent:None,title:String::new()},cx);
            s.focus_document(w,cx);
            TREE_POINTS.with_borrow_mut(|p|p.clear());
        }
        745|746=>{
            let Some(pos)=point(if phase==745{"A.md"}else{"B.svg"})else{return false};
            let modifiers=Modifiers{alt:phase==745,shift:phase==746,..Default::default()};
            w.on_next_frame(move|w,cx|click_modifiers(pos,MouseButton::Left,modifiers,w,cx));
        }
        747|750=>{
            let (from,to)=if phase==747{
                assert_eq!(s.selection.files.len(),2);
                (point("B.svg"),point("Dest/"))
            }else{
                (point("Dest/A.md"),TREE_POINTS.with_borrow(|p|p.get(&1).copied()))
            };
            let (Some(from),Some(to))=(from,to)else{return false};
            w.on_next_frame(move|w,cx|{
                use gpui::{MouseButton,MouseDownEvent,MouseMoveEvent,MouseUpEvent,PlatformInput};
                let button=MouseButton::Left;
                w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:from,pressed_button:None,modifiers:Default::default()}),cx);
                w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position:from,click_count:1,modifiers:Default::default(),first_mouse:false}),cx);
                for position in [from+(to-from)*0.45,to]{
                    w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:Some(button),modifiers:Default::default()}),cx);
                }
                w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position:to,click_count:1,modifiers:Default::default()}),cx);
            });

        }
        748=>{
            let p=s.rename.as_ref().and_then(|r|r.plan.as_ref()).unwrap_or_else(||panic!("drop {}",s.status));
            assert_eq!(p.moves().len(),2);
            assert_eq!(p.count(),3);
            s.action(Cmd::ApplyMove(vault::LinkPolicy::Once),w,cx);
        }
        749=>{
            assert_eq!(s.tabs[s.active].n.path,"Dest/A.md","{}",s.status);
            assert_eq!(s.tabs[s.active].n.text,"[home](../C.md)");
            assert_eq!(s.v.read("C.md").unwrap().text,"[A](Dest/A.md) ![](Dest/B.svg)");
            let marks=s.v.workspace().unwrap().bookmarks;
            assert!(marks.contains("Dest/A.md")&&marks.contains("Dest/B.svg"));
            TREE_POINTS.with_borrow_mut(|p|p.clear());
        }
        751=>{
            assert_eq!(s.rename.as_ref().and_then(|r|r.plan.as_ref()).map(|p|p.to()),Some("A.md"),"{}",s.status);
            s.action(Cmd::Cancel,w,cx);
            s.action(Cmd::UndoMove,w,cx);
            phase=752;return false
        }
        _=>unreachable!()
    }
    phase+=1;cx.notify();return false;
 }
 #[cfg(windows)]
 if phase==752{
    assert_eq!(s.tabs[s.active].n.path,"A.md","{}",s.status);
    assert_eq!(s.v.read("C.md").unwrap().text,"[A](A.md) ![](B.svg)");
    let marks=s.v.workspace().unwrap().bookmarks;
    assert!(marks.contains("A.md")&&marks.contains("B.svg"));
    eprintln!("Tree drag batch, root drop cancel, tab, bookmarks, links and undo OK");
    s.open_in_window("C.md".into(),w,cx);
    phase=753;return false
 }
 #[cfg(windows)]
 if (753..=764).contains(&phase){
    let dir=lab.path().join("batch");
    let point=|path:&str|{let i=s.paths.iter().position(|p|p==path)?; TREE_POINTS.with_borrow(|p|p.get(&(100+i)).copied())};
    let screen=w.display(cx).unwrap().id();
    let Some(h)=s.tabs.iter().find_map(|t|t.popout) else{return false};
    match phase{
        753=>{
            assert!(s.tabs.iter().all(|t|t.n.path!="D.md"));
            let mixed=["B.svg".into(),"D.md".into()].into_iter().collect();
            s.send_tree_notes(&mixed,"D.md",h,w,cx);
            assert!(s.status.contains("Markdown")&&s.window_tabs(h).len()==1&&s.tabs.iter().all(|t|t.n.path!="D.md"));
            s.selection.files=["A.md".into(),"D.md".into()].into_iter().collect();
            s.tabs[s.active].e.update(cx,|e,cx|e.set_selected_range(1..5,cx));
            h.update(cx,|_,other,cx|{
                assert_eq!(other.display(cx).unwrap().id(),screen);
                other.activate_window()
            }).unwrap();
            TREE_POINTS.with_borrow_mut(|p|p.clear());
        }
        754=>{
            let Some(from)=point("A.md")else{return false};
            // The editor body accepts dropped links. Drop on the tab strip
            // to transfer the notes themselves without editing C.md.
            let to=h.update(cx,|_,child,_|{
                let bounds=child.bounds();
                gpui::point(bounds.center().x,bounds.top()+gpui::px(20.))
            }).unwrap()-w.bounds().origin;
            if super::tabs::destination(w,to,cx).is_none_or(|d|d.window_id()!=h.window_id()){
                h.update(cx,|_,other,_|other.activate_window()).unwrap();
                return false
            }
            w.on_next_frame(move|w,cx|{
                use gpui::{MouseButton,MouseDownEvent,MouseMoveEvent,MouseUpEvent,PlatformInput};
                let button=MouseButton::Left;
                w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:from,pressed_button:None,modifiers:Default::default()}),cx);
                w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position:from,click_count:1,modifiers:Default::default(),first_mouse:false}),cx);
                for position in [from+(to-from)*0.45,to]{
                    w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:Some(button),modifiers:Default::default()}),cx);
                }
                w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position:to,click_count:1,modifiers:Default::default()}),cx);
            });


        }
        755=>{
            assert_eq!(s.window_tabs(h).len(),3,"{}",s.status);
            let t=s.window_tab(h).unwrap();
            assert_eq!(t.n.path,"A.md");
            assert_eq!(t.e,s.tabs[s.active].e);
            assert_eq!(t.e.read(cx).selected_range(),1..5);
            assert!(s.selection.files.is_empty());
            assert_eq!(fs::read_to_string(dir.join("D.md")).unwrap(),"closed");
            s.workspace.bookmarks_enabled=false;
            s.selection.files=["A.md".into(),"D.md".into()].into_iter().collect();
            w.activate_window();
            TREE_POINTS.with_borrow_mut(|p|p.clear());
        }
        756=>{
            let Some(pos)=point("D.md")else{return false};
            w.on_next_frame(move|w,cx|live_button(pos,false,gpui::MouseButton::Right,w,cx));
        }
        757=>menu_from_end(w,2),
        758=>w.on_next_frame(move|w,cx|key("enter",w,cx)),
        759=>{
            let r=s.rename.as_ref().unwrap_or_else(||panic!("menu {}",s.status));
            assert_eq!(r.input.read(cx).value().as_ref(),"/");
            assert_eq!(s.choose_destination("Dest/",w,cx).unwrap(),"Dest/");
            assert!(s.picker.is_none());
            w.on_next_frame(move|w,cx|key("enter",w,cx));
        }
        760=>{
            let p=s.rename.as_ref().and_then(|r|r.plan.as_ref()).unwrap_or_else(||panic!("plan {}",s.status));
            assert_eq!(p.moves().len(),2);
            s.action(Cmd::ApplyMove(vault::LinkPolicy::Once),w,cx);
            assert!(s.move_progress.is_some());
            let e=s.window_tab(h).unwrap().e.clone();
            h.update(cx,|_,other,cx|e.update(cx,|ed,cx|{
                ed.set_selected_range(0..0,cx);
                ed.insert("LATE ",other,cx);
            })).unwrap();
            assert!(!s.sync(w,cx));
        }
        761=>{
 if !copy_started {
            let t=s.window_tab(h).unwrap();
            assert_eq!(t.n.path,"Dest/A.md","{}",s.status);
            assert!(t.conflict.is_some());
            assert_eq!(t.e.read(cx).value().as_ref(),"LATE [home](C.md)");
            assert_eq!(fs::read_to_string(dir.join("Dest/A.md")).unwrap(),"[home](../C.md)");
            s.action(Cmd::KeepBoth,w,cx);
 copy_started=true;
 return false;
 }
 copy_started=false;
            let t=s.window_tab(h).unwrap();
            assert_ne!(t.n.path,"Dest/A.md");
            assert_eq!(fs::read_to_string(dir.join(&t.n.path)).unwrap(),"LATE [home](C.md)");
            s.action(Cmd::UndoMove,w,cx);
        }
        762=>{
            assert_eq!(fs::read_to_string(dir.join("A.md")).unwrap(),"[home](C.md)");
            assert_eq!(fs::read_to_string(dir.join("D.md")).unwrap(),"closed");
            assert!(s.window_tabs(h).iter().any(|t|t.n.path=="D.md"));
            assert_eq!(fs::read_to_string(dir.join(&s.tabs[s.active].n.path)).unwrap(),"LATE [home](C.md)");
            eprintln!("Tree to popout drag, mixed selection rejection, batch menu without bookmarks, detached late edit, conflict copy and undo OK");
            h.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-w",other,cx))).unwrap();
        }
        763|764=>{
            h.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-w",other,cx))).unwrap();
        }
        _=>unreachable!()
    }

    phase+=1;cx.notify();return false;
 }
 #[cfg(windows)]
 if (765..=773).contains(&phase){
    use gpui::{MouseButton,MouseDownEvent,MouseMoveEvent,MouseUpEvent,PlatformInput,point,px};
    let button=MouseButton::Left;
    let dir=lab.path().join("scroll-tree");
    match phase{
        765=>{
            if s.tabs.iter().any(|t|t.popout.is_some()){return false}
            for i in 0..320{fs::create_dir_all(dir.join(format!("F{i:03}"))).unwrap()}
            fs::write(dir.join("F000/Note.md"),"original").unwrap();
            fs::write(dir.join("Index.md"),"[[F000/Note]]").unwrap();
            s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
            s.left=true;s.right=false;
            s.action(Cmd::Clear,w,cx);
            s.focus_document(w,cx);
            TREE_POINTS.with_borrow_mut(|p|p.clear());
        }
        766=>{
            if s.paths.first().is_none_or(|p|p!="F000/"){return false}
            assert_eq!(s.paths.len(),322);
            let Some(from)=TREE_POINTS.with_borrow(|p|p.get(&100).copied())else{return false};
            assert!(TREE_POINTS.with_borrow(|p|p.len())<100,"tree should be virtualized");
            let bounds=s.tree_scroll.0.borrow().base_handle.bounds();
            assert!(s.tree_scroll.0.borrow().base_handle.max_offset().y>px(50.));
            let to=point(bounds.center().x,bounds.bottom()-px(4.));
            w.on_next_frame(move|w,cx|{
                w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:from,pressed_button:None,modifiers:Default::default()}),cx);
                w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position:from,click_count:1,modifiers:Default::default(),first_mouse:false}),cx);
                for position in [from+point(px(12.),px(0.)),to]{
                    w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:Some(button),modifiers:Default::default()}),cx);
                }
                assert!(cx.has_active_drag());
            });
        }
        767=>{
            let scroll=s.tree_scroll.0.borrow().base_handle.clone();
            let bounds=scroll.bounds();
            let edge=point(bounds.center().x,bounds.bottom()-px(4.));
            let pointer=w.mouse_position();
            if waiting%10==0 || pointer!=edge{
                eprintln!("Edge drag {waiting}: {:?} pointer {pointer:?} edge {edge:?} active {}",scroll.offset(),cx.has_active_drag());
            }
            assert!(cx.has_active_drag()&&super::tree_selection::dragging(w,cx),"lost tree drag at {:?}",scroll.offset());
            if scroll.offset().y>px(-6060.)&&waiting<65{
                // Re-establish the synthetic hold if a real pointer event
                // displaced it. Never move or capture the physical cursor.
                if pointer!=edge{
                    w.on_next_frame(move|w,cx|{
                        w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:edge,pressed_button:Some(button),modifiers:Default::default()}),cx);
                    });
                }
                return false
            }
            assert!(scroll.offset().y<=px(-6060.),"scroll {:?} max {:?} pointer {pointer:?} edge {edge:?}",scroll.offset(),scroll.max_offset());
            let center=bounds.center();
            TREE_POINTS.with_borrow_mut(|p|p.clear());
            w.on_next_frame(move|w,cx|{
                w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:center,pressed_button:Some(button),modifiers:Default::default()}),cx);
            });
        }
        768=>{
            let bounds=s.tree_scroll.0.borrow().base_handle.bounds();
            let to=TREE_POINTS.with_borrow(|p|p.range(300..421).map(|(_,pos)|*pos).filter(|pos|bounds.contains(pos)).min_by_key(|pos|f32::from(pos.y-bounds.center().y).abs() as i32)).unwrap();
            w.on_next_frame(move|w,cx|{
                w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:to,pressed_button:Some(button),modifiers:Default::default()}),cx);
                w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position:to,click_count:1,modifiers:Default::default()}),cx);
            });
        }
        769=>{
            let p=s.rename.as_ref().and_then(|r|r.plan.as_ref()).unwrap_or_else(||panic!("folder drag {}",s.status));
            assert_eq!(p.from(),"F000/");
            assert!(p.to()>="F199/", "{}",p.to());
            assert!(p.to().ends_with("/F000/"));
            assert_eq!(p.count(),1);
            s.action(Cmd::ApplyMove(vault::LinkPolicy::Once),w,cx);
        }
        770=>{
            let path=&s.tabs[s.active].n.path;
            assert!(path.ends_with("/F000/Note.md"),"{path} {}",s.status);
            assert_eq!(fs::read_to_string(dir.join(path)).unwrap(),"original");
            assert_eq!(s.v.read("Index.md").unwrap().text,format!("[[{}]]",path.trim_end_matches(".md")));
            eprintln!("Tree edge auto scroll, folder drag, note and inbound link OK");
            s.tree_scroll.scroll_to_item(321,gpui::ScrollStrategy::Bottom);
            TREE_POINTS.with_borrow_mut(|p|p.clear());
        }
        771=>{
            if s.paths.last().is_none_or(|p|p!="Index.md"){return false}
            let Some(pos)=TREE_POINTS.with_borrow(|p|p.get(&421).copied())else{return false};
            w.on_next_frame(move|w,cx|click_modifiers(pos,button,gpui::Modifiers{alt:true,..Default::default()},w,cx));
        }
        772=>{
            assert!(s.selection.files.contains("Index.md"));
            let Some(i)=s.paths.iter().position(|p|p.ends_with("/F000/Note.md"))else{unreachable!()};
            assert!(i>200);
            s.tree_scroll.scroll_to_item(i,gpui::ScrollStrategy::Center);
            TREE_POINTS.with_borrow_mut(|p|p.clear());
        }
        773=>{
            let i=s.paths.iter().position(|p|p.ends_with("/F000/Note.md")).unwrap();
            let Some(pos)=TREE_POINTS.with_borrow(|p|p.get(&(100+i)).copied())else{return false};
            w.on_next_frame(move|w,cx|click_modifiers(pos,button,gpui::Modifiers{shift:true,..Default::default()},w,cx));
        }
        _=>unreachable!()
    }
    phase+=1;cx.notify();return false;
 }
 #[cfg(windows)]
 if phase==774{
    assert_eq!(s.selection.files.len(),2);
    assert!(s.selection.files.contains("Index.md")&&s.selection.files.contains(&s.tabs[s.active].n.path));
    eprintln!("Virtual explorer 322 entries, drag across 200 and selection on recycled rows OK");
    let path=s.tabs[s.active].n.path.clone();
    s.collapsed.insert(format!("{}/",path.split('/').next().unwrap()));
    s.collapsed.insert("F010/".into());
    s.left=false;
    s.term="test".into();
    s.q.update(cx,|q,cx|q.set_value("test",w,cx));
    s.offset=200;
    s.refresh(cx);
    s.tree_scroll.scroll_to_item_strict(0,gpui::ScrollStrategy::Top);
    TREE_POINTS.with_borrow_mut(|p|p.clear());
    let command=s.commands("Показать текущий файл в дереве").into_iter().find(|(_,cmd)|matches!(cmd,Cmd::RevealTree)).unwrap().1;
    s.action(command,w,cx);
    phase=775;return false
 }
 #[cfg(windows)]
 if phase==775||phase==776{
    let path=if phase==775{s.tabs[s.active].n.path.as_str()}else{"F319/"};
    let Some(i)=s.paths.iter().position(|p|p==path)else{return false};
    let Some(pos)=TREE_POINTS.with_borrow(|p|p.get(&(100+i)).copied())else{return false};
    let bounds=s.tree_scroll.0.borrow().base_handle.bounds();
    assert!(bounds.contains(&pos)&&i>200,"{i} {pos:?} {bounds:?}");
    assert!(s.left&&!s.bookmarks&&s.term.is_empty()&&s.q.read(cx).value().is_empty()&&s.selection.files.is_empty()&&s.offset==0);
    assert_eq!(s.collapsed,std::collections::BTreeSet::from(["F010/".to_string()]));
    if phase==775{
        assert!((pos.y-bounds.center().y).abs()<gpui::px(36.));
        s.collapsed.insert("F319/".into());
        s.bookmarks=true;
        TREE_POINTS.with_borrow_mut(|p|p.clear());
        s.action(Cmd::VisitMark(vault::Bookmark::Folder("F319/".into())),w,cx);
        phase=776;return false
    }
    assert!(s.paths.first().is_some_and(|p|p=="F001/"));
    eprintln!("Reveal active file and bookmarked folder beyond 200, stale search cancelled, unrelated folds intact OK");
    phase=721;return false
 }
 #[cfg(windows)]
 if (721..=724).contains(&phase){
    let dir=lab.path().join("busy-tree");
    let timed_frame=|w:&mut Window,cx:&mut gpui::Context<super::Desk>|{
        let now=std::time::Instant::now();
        let frames=move_frames.clone();
        let desk=cx.weak_entity();
        w.on_next_frame(move|_,cx|{
            if desk.upgrade().is_some_and(|s|s.read(cx).move_progress.is_some()){
                frames.set(frames.get()+1);
                eprintln!("Frame during file transaction {} · {:?}",frames.get(),now.elapsed());
            }
        });
    };
    match phase{
        721=>{
            fs::create_dir_all(dir.join("Media")).unwrap();
            for i in 0..250{
                fs::write(dir.join(format!("Media/{i}.svg")),RESTART_SVG).unwrap();
            }
            for i in 0..1000{
                let body=if i<64 {format!("![[Media/{i}.svg|60]]")}else{"Текст ".repeat(512)};
                fs::write(dir.join(format!("Note{i}.md")),body).unwrap();
            }
            s.enter_vault(vault::Vault::open(&dir).unwrap(),w,cx);
            assert_eq!(s.tabs[s.active].n.path,"Note0.md");
            TREE_POINTS.with_borrow_mut(|p|p.clear());
            s.action(Cmd::RenameEntry("Media/".into()),w,cx);
            s.rename.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("Images",w,cx));
            s.action(Cmd::PlanMove,w,cx);
        }
        722=>{
            let Some(pos)=TREE_POINTS.with_borrow(|p|p.get(&351).copied())else{return false};
            assert_eq!(s.paths.len(),1251);
            assert_eq!(s.paths[251],"Note0.md");
            assert!(s.tree_scroll.0.borrow().base_handle.bounds().contains(&pos));
            eprintln!("Initial tree reveal at row 252 of 1251 OK");
            assert_eq!(s.rename.as_ref().unwrap().plan.as_ref().unwrap().count(),64);
            s.action(Cmd::ApplyMove(vault::LinkPolicy::Once),w,cx);
            assert!(s.move_progress.is_some());
            timed_frame(w,cx);
            // Model a late callback that was already queued before input was blocked.
            s.tabs[s.active].e.update(cx,|e,cx|e.insert("LOCAL",w,cx));
            assert!(!s.sync(w,cx));
        }
        723=>{
            assert_eq!(move_frames.get(),1);
 if !copy_started {
            let t=&s.tabs[s.active];
            assert!(t.e.read(cx).value().contains("LOCAL") && t.conflict.is_some());
            assert_eq!(fs::read_to_string(dir.join("Note0.md")).unwrap(),"![[Images/0.svg|60]]");
            s.action(Cmd::KeepBoth,w,cx);
 copy_started=true;
 return false;
 }
 copy_started=false;
            assert_ne!(s.tabs[s.active].n.path,"Note0.md");
            assert!(s.tabs[s.active].n.text.contains("LOCAL"));
            s.action(Cmd::UndoMove,w,cx);
            assert!(s.move_progress.is_some(),"{}",s.status);
            timed_frame(w,cx);
        }
        724=>{
            assert_eq!(move_frames.get(),2);
            for i in 0..64{
                assert_eq!(fs::read_to_string(dir.join(format!("Note{i}.md"))).unwrap(),format!("![[Media/{i}.svg|60]]"));
            }
            assert!(fs::read_to_string(dir.join(&s.tabs[s.active].n.path)).unwrap().contains("LOCAL"));
            assert!(dir.join("Media/249.svg").exists() && !dir.join("Images").exists());
            assert!(!dir.join(".obsidian").exists());
            eprintln!("Background move and undo, two UI frames, late edit and conflict copy OK");
            phase=113;return false
        }
        _=>unreachable!()
    }
    phase+=1;cx.notify();return false;
 }
 if (470..530).contains(&phase){
 let stage=(phase-470)%30;
 let pass=(phase-470)/30;
 assert!(waiting<100,"P1 stalled at phase {phase}, route {}",session.route()+1);
 assert_ne!(w.display(cx).unwrap().id(),cx.primary_display().unwrap().id());
 let route=lab.path().join(format!("route-{}",session.route()));
 let files=["Обзор.md","Архив/А.md","Проекты/А.md","Цикл.md","Ёж 42.md","Доска.canvas","образец.svg","Реестр.base"];
 let parent=files[0];
 let child=files[2];
 let expected=fs::read_to_string(originals.join(child)).unwrap();
 let checked=expected.replace("- [ ]","- [x]");
 let mut send="";
 match stage{
 0=>{
 session.begin(pass);
 assert!(s.save_session(w,cx));
 for file in files{
 let dest=route.join(file);
 fs::create_dir_all(dest.parent().unwrap()).unwrap();
 fs::copy(originals.join(file),dest).unwrap();
 }
 s.enter_vault(vault::Vault::open(&route).unwrap(),w,cx);
 assert!(s.closed.is_empty());
 s.edit_note("Цикл.md".into(),w,cx);
 send="ctrl-o"
 }
 1=>s.picker.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("Карта",w,cx)),
 2=>{
 let p=s.picker.as_ref().unwrap();
 if p.pending || !matches!(p.rows.first(),Some((_,Cmd::Open(path))) if path==parent){return false}
 send="ctrl-enter"
 }
 3=>{
 assert_eq!(s.tabs[s.active].n.path,parent);
 assert_eq!(s.tabs.len(),3);
 assert!(s.tabs.iter().any(|t|t.n.path=="Цикл.md"));
 assert!(s.workspace.live);
 if (4..=10).contains(&card_step){
    match card_step{
        4=>{
            split_sides=(s.left,s.right);
            s.left=false;s.right=false;
            s.action(Cmd::Split(false),w,cx);
        }
        5=>{
            let p=s.split.as_ref().unwrap();
            if p.live.1.painted.get().is_none() || !p.live.1.cards.painted.get(){return false}
            assert_eq!(p.live.1.painted.get(),s.tabs[s.active].live.1.painted.get());
            let offset=s.tabs[s.active].n.text.find("![[образец.svg").unwrap();
            p.mirror.update(cx,|ed,cx|ed.set_selected_range(offset..offset,cx));
        }
        6=>{
            let p=s.split.as_ref().unwrap();
            if p.live.1.painted.get().is_some(){return false}
            assert!(s.tabs[s.active].live.1.painted.get().is_some());
            p.mirror.update(cx,|ed,cx|ed.set_selected_range(0..0,cx));
            s.action(Cmd::Read,w,cx);
        }
        7=>{
            assert!(s.preview());
            let p=s.split.as_ref().unwrap();
            assert!(!p.state.reading);
            if p.live.1.painted.get().is_none(){return false}
            let Some(point)=p.live.1.cards.first_task() else{return false};
            w.on_next_frame(move|w,cx|live_click(point,false,w,cx));
        }
        8=>{
            assert!(!s.preview());
            let p=s.split.as_ref().unwrap();
            assert!(p.state.second_active && p.state.reading);
            assert_eq!(fs::read_to_string(route.join(child)).unwrap(),checked);
            assert_eq!(fs::read(route.join(parent)).unwrap(),fs::read(originals.join(parent)).unwrap());
            w.on_next_frame(move|w,cx|session::route_key("ctrl-z",w,cx));
        }
        9=>{
            assert_eq!(fs::read_to_string(route.join(child)).unwrap(),expected);
            s.action(Cmd::OtherRead,w,cx);
        }
        10=>{
            let p=s.split.as_ref().unwrap();
            if p.live.1.painted.get().is_none()||p.live.1.cards.first_task().is_none(){return false}
            assert_eq!(p.mirror.read(cx).value(),s.tabs[s.active].e.read(cx).value());
            // Return to the original group so the later close/reopen scenario
            // retains its original tab order and neighbour.
            s.action(Cmd::SwitchGroup,w,cx);
            assert!(!s.split.as_ref().unwrap().state.second_active);
            s.action(Cmd::MergeGroups,w,cx);
            (s.left,s.right)=split_sides;
            eprintln!("Live split SVG independent selection mirrored task undo OK");
        }
        _=>unreachable!()
    }
    card_step+=1;cx.notify();return false;
 }
 let t=&s.tabs[s.active];
 if !t.live.1.cards.painted.get(){return false}
 let Some((line,size))=t.live.1.painted.get() else{return false};
 let Some(pos)=t.live.1.cards.first_task() else{return false};
 if card_step<4{
     assert_eq!(fs::read_to_string(route.join(child)).unwrap(),if card_step%2==0{&expected}else{&checked}.as_str());
     assert_eq!(fs::read(route.join(parent)).unwrap(),fs::read(originals.join(parent)).unwrap());
     if card_step==0{
         w.on_next_frame(move|w,cx|live_click(pos,false,w,cx));
     }else{
         // Resolve the MCP operation against the same snapshot as the next
         // keyboard gesture. Only the gesture performs a write.
         if t.settled_live_notes(cx).is_none(){return false}
         let redo=card_step==2;
         let (cards,_)=s.mcp_note_links(None,None,"desktop_note_cards",&serde_json::json!({"limit":100}),w,cx).unwrap();
         let item=cards["items"].as_array().unwrap().iter().find(|row|{
             row["task"]["path"]==child && row["task"][if redo{"canRedo"}else{"canUndo"}]==true
         }).expect("Live task history step");
         let mut args=serde_json::json!({"operation":"task","card":item["card"],"row":item["row"],
             "path":child,"token":cards["token"],"taskHistory":if redo{"redo"}else{"undo"}});
         let (reply,action)=s.mcp_note_links(None,None,"desktop_card_control",&args,w,cx).unwrap();
         assert_eq!(reply["done"],redo);
         assert!(matches!(action,Some(crate::preview::NoteAction::CardTaskHistory(_,_,dir)) if dir==redo));
         args["done"]=serde_json::json!(redo);
         assert!(s.mcp_note_links(None,None,"desktop_card_control",&args,w,cx).is_err());
         let chord=if card_step==2{"ctrl-y"}else{"ctrl-z"};
         w.on_next_frame(move|w,cx|session::route_key(chord,w,cx));
     }
     card_step+=1;
     cx.notify();
     return false;
 }
 card_step=0;
 assert_eq!(fs::read_to_string(route.join(child)).unwrap(),expected);
 eprintln!("Live embedded task click undo redo undo OK");
 let offset=t.n.text.find("![[образец.svg").unwrap();
 assert_eq!(line,t.n.text[..offset].matches('\n').count());
 assert_eq!(size.width,gpui::px(64.));
 assert!((f32::from(size.height)-25.6).abs()<0.01);
 t.e.update(cx,|ed,cx|ed.set_selected_range(offset..offset,cx));
 send="ctrl-p"
 }
 4=>{
 if s.tabs[s.active].live.1.painted.get().is_some(){return false}
 s.tabs[s.active].e.update(cx,|ed,cx|ed.set_selected_range(0..0,cx));
 s.picker.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("Чтение / правка",w,cx));
 }
 5=>{
 if !matches!(s.picker.as_ref().unwrap().rows.first(),Some((_,Cmd::Read))){return false}
 send="enter"
 }
 6=>{assert!(s.preview());send="ctrl-e"}
 7=>{
 assert!(!s.preview());
 if s.tabs[s.active].live.1.painted.get().is_none(){return false}
 if !s.tabs[s.active].live.1.cards.painted.get(){return false}
 eprintln!("Live note and SVG OK");
 eprintln!("Live SVG 64 x 25.6 OK");
 let e=s.tabs[s.active].e.clone();
 e.update(cx,|ed,cx|ed.set_selected_range(0..3,cx));
 s.action(Cmd::Link(parent.into(),"Проекты/А|проект".into()),w,cx);
 assert_eq!(s.tabs[s.active].n.path,child);
 send="alt-left"
 }
 8=>{
 assert_eq!(s.tabs[s.active].n.path,parent);
 assert_eq!(s.tabs[s.active].e.read(cx).selected_range(),0..3);
 s.action(Cmd::Open(child.into()),w,cx);
 s.action(Cmd::Backlinks,w,cx);
 }
 9=>{
 let Some(result)=&s.backlinks.as_ref().unwrap().result else{return false};
 let r=result.as_ref().unwrap();
 assert_eq!(r.linked.iter().find(|f|f.path==parent).unwrap().count,4);
 assert_eq!(r.linked.iter().find(|f|f.path=="Доска.canvas").unwrap().count,1);
 s.action(Cmd::PinLinks,w,cx);
 assert_eq!(s.pinned_path().as_deref(),Some(child));
 send="ctrl-shift-f"
 }
 10=>{
 assert!(s.q.read(cx).focus_handle(cx).is_focused(w));
 s.q.update(cx,|q,cx|q.set_value("маяк",w,cx));
 }
 11=>{
 if pass==1 && pane_step<3{
    let id=match pane_step{
        0=>{if s.term!="маяк" || s.results.is_none(){return false;} 80063}
        1=>{if !s.term.is_empty() || s.paths.is_empty(){return false;}
            assert_eq!(s.parked_query.as_deref(),Some("маяк"));
            assert!(s.q.read(cx).value().is_empty());
            80062}
        _=>{if !s.bookmarks{return false;}80064}
    };
    let Some(point)=TREE_POINTS.with_borrow_mut(|p|p.remove(&id)) else{cx.notify();return false};
    w.on_next_frame(move|w,cx|live_click(point,false,w,cx));
    pane_step+=1;cx.notify();return false;
 }
 let Some(r)=&s.results else{return false};
 if s.term!="маяк"{return false}
 if pass==1{
    assert!(!s.bookmarks && s.parked_query.is_none());
    assert!(s.q.read(cx).focus_handle(cx).is_focused(w));
    eprintln!("Files, bookmarks and search restore the query and focus OK");
 }
 assert_eq!(r.groups.len(),2);
 assert_eq!(r.groups.iter().map(|g|g.count).sum::<usize>(),3);
 s.action(Cmd::Open(parent.into()),w,cx);
 assert_eq!(s.link_tab().unwrap().n.path,child);
 s.action(Cmd::Unlinked,w,cx);
 assert_eq!(s.right_tab(),vault::RightTab::Mentions);
 assert_eq!(s.term,"маяк");
 send="ctrl-e"
 }
 12=>{
 assert!(s.preview());
 let task=s.page.iter().find_map(|r|r.task.clone()).unwrap();
 s.action(Cmd::ToggleTask(task),w,cx);
 assert_eq!(fs::read_to_string(route.join(child)).unwrap(),checked);
 send="ctrl-z"
 }
 13=>{assert_eq!(fs::read_to_string(route.join(child)).unwrap(),expected);send="ctrl-y"}
 14=>{
 assert_eq!(fs::read_to_string(route.join(child)).unwrap(),checked);
 if pass==0{send="ctrl-w"}else{
    let point=TREE_POINTS.with_borrow(|p|p[&14]);
    w.on_next_frame(move|w,cx|live_click(point,false,w,cx));
 }
 }
 15=>{
 if pass==1 && s.tabs.iter().any(|t|t.n.path==parent){return false;}
 assert!(s.tabs.iter().all(|t|t.n.path!=parent));
 assert!(s.tabs.iter().any(|t|t.n.path==child));
 if pass==1{eprintln!("Active tab close button keeps neighbour OK");}
 send="ctrl-shift-t"
 }
 16=>{
 assert_eq!(s.tabs[s.active].n.path,parent);
 assert!(s.preview());
 assert_eq!(s.term,"маяк");
 if pass==1{
    match pane_step{
        3=>{
            note_plus=TREE_POINTS.with_borrow_mut(|p|p.remove(&6));
            assert!(note_plus.is_some());
            w.on_next_frame(move|w,cx|session::route_key("ctrl-t",w,cx));
            pane_step=4;cx.notify();return false;
        }
        4=>{
            if s.empty_tabs.is_empty(){return false;}
            assert_eq!(s.empty_tabs,[true]);
            let Some(point)=TREE_POINTS.with_borrow(|p|p.get(&6).copied()) else{return false};
            assert_eq!(note_plus,Some(point));
            assert_eq!(s.link_tab().unwrap().n.path,child);
            assert_eq!(s.right_tab(), RightTab::Mentions);
            eprintln!("New tab button stays at {point:?} with pinned mentions");
            w.on_next_frame(move|w,cx|live_click(point,false,w,cx));
            pane_step=5;cx.notify();return false;
        }
        5=>{
            if s.empty_tabs.len()<2{return false;}
            assert_eq!(s.empty_tabs,[false,true]);
            s.action(Cmd::Cycle(false),w,cx);
            assert_eq!(s.empty_tabs,[true,false]);
            s.action(Cmd::Close,w,cx);
            s.action(Cmd::Close,w,cx);
            assert!(s.empty_tabs.is_empty());
            // Closing the last blank selects the adjacent document in strip order.
            assert!(s.tabs.iter().any(|t|t.n.path==parent));
            assert!(s.tabs.iter().any(|t|t.n.path==child));
            s.open(parent.into(),w,cx);
            assert_eq!(s.tabs[s.active].n.path,parent);
            assert_eq!(s.v.read(&s.tabs[s.active].n.path).unwrap().rev,s.tabs[s.active].n.rev);
            eprintln!("Ctrl+T and plus create pathless tabs, switch and close OK");
        }
        _=>unreachable!()
    }
 }
 send="f2"
 }
 17=>{assert!(s.rename.is_some());send="escape"}
 18=>{assert!(s.rename.is_none());send="ctrl-g"}
 19=>{assert!(s.graph.is_some());send="ctrl-w"}
 20=>{assert!(s.graph.is_none());send="ctrl-shift-t"}
 21=>{assert!(s.graph.is_some());send="ctrl-w"}
 22=>{assert!(s.graph.is_none());send="ctrl-,"}
 23=>{
 let Some(h)=s.preferences_window else{return false};
 assert_eq!(h.update(cx,|_,other,cx|other.display(cx).unwrap().id()).unwrap(),w.display(cx).unwrap().id());
 h.update(cx,|_,other,_|other.remove_window()).unwrap();
 }
 24=>{s.action(Cmd::Menu,w,cx);assert!(s.tab_menu);}
 25=>{
 s.action(Cmd::Menu,w,cx);
 assert!(s.save_session(w,cx));
 session::check_route(&route,&originals,&files,child,&checked);
 let saved=s.v.layouts().unwrap().recent;
 assert_eq!(saved.first().unwrap(),parent);
 assert_eq!(saved.iter().filter(|p|p.as_str()==parent).count(),1);
 s.enter_vault(vault::Vault::open(&route).unwrap(),w,cx);
 assert_eq!(s.right_tab(),vault::RightTab::Mentions);
 assert_eq!(s.pinned_path().as_deref(),Some(child));
 s.action(Cmd::PinLinks,w,cx);
 assert_eq!(s.link_tab().unwrap().n.path,parent);
 send="ctrl-o";
 }
 26=>{
 let p=s.picker.as_ref().unwrap();
 if p.pending{return false}
 assert!(matches!(&p.rows[0].1,Cmd::Open(path) if path==parent),"{:?}",p.rows[0].0);
 assert!(p.rows[0].0.contains("Недавнее"));
 assert!(p.rows.iter().any(|(label,cmd)|matches!(cmd,Cmd::Open(path) if path==child) && label.contains("Недавнее")));
 p.input.update(cx,|q,cx|q.set_value("крт",w,cx));
 }
 27=>{
 let p=s.picker.as_ref().unwrap();
 if p.pending{return false}
 assert!(matches!(&p.rows[0].1,Cmd::Open(path) if path==parent));
 assert!(p.rows[0].0.contains("Карта"));
 send="ctrl-alt-enter"
 }
 28=>{
 assert!(s.split.is_some());
 assert_eq!(s.selected_link(false).unwrap().path(s),parent);
 assert_eq!(s.tabs.iter().filter(|t|t.n.path==parent).count(),1);
 // Close the linked view first, so reopen targets a document, not a linked view.
 s.action(Cmd::MergeGroups,w,cx);
 assert_eq!(s.selected_link(false).unwrap().path(s),parent);
 s.action(Cmd::Close,w,cx);
 s.open(parent.into(),w,cx);
 assert!(s.tabs.len()>1);
 assert_eq!(s.tabs[s.active].n.path,parent);
 s.action(Cmd::CloseOthers,w,cx);
 assert_eq!(s.tabs.len(),1);
 send="ctrl-shift-t";
 }
 29=>{
 assert_eq!(s.tabs.len(),2);
 assert!(s.save_session(w,cx));
 let saved=s.v.layouts().unwrap();
 assert!(saved.recent.len()>=2);
 let item=saved.recent.last().unwrap();
 s.forget_documents(Some(item),cx);
 let mut one=saved.clone();
 one.recent.pop();
 assert_eq!(s.v.layouts().unwrap(),one);
 let mut concurrent=one.clone();
 concurrent.recent.push(item.clone());
 s.v.save_layouts(&one,&concurrent).unwrap();
 s.action(Cmd::ClearRecent,w,cx);
 assert_eq!(s.recent_documents,one.recent);
 assert_eq!(s.v.layouts().unwrap(),concurrent);
 s.v.save_layouts(&concurrent,&one).unwrap();
 s.action(Cmd::ClearRecent,w,cx);
 one.recent.clear();
 assert_eq!(s.v.layouts().unwrap(),one);
 s.enter_vault(vault::Vault::open(&route).unwrap(),w,cx);
 assert!(s.recent_documents.is_empty());
 assert_eq!(s.tabs.len(),2);
 session::check_route(&route,&originals,&files,child,&checked);
 s.edit_note(parent.into(),w,cx);
 s.action(Cmd::Outgoing,w,cx);
 s.update_outgoing(w,cx);
 let rows=&s.sidebar.cache.as_ref().unwrap().1;
 assert_eq!(rows.iter().find(|r|r.label=="Пробел").unwrap().target,"Ёж%2042.md");
 let link=rows.iter().find(|r|r.target.ends_with("#^block-id")).unwrap().target.clone();
 s.action(Cmd::PinPanel(vault::RightTab::Outgoing),w,cx);
 if pass==1 {
    s.action(Cmd::NewTab,w,cx);
    s.sidebar.cache=None;
    s.update_outgoing(w,cx);
    assert!(s.sidebar.cache.as_ref().unwrap().1.iter().any(|r|r.target==link));
    assert_eq!(s.outgoing_tab().unwrap().n.path,parent);
    assert!(s.enabled(&Cmd::LinkPage(0)));
 }
 s.action(Cmd::Link(parent.into(),link),w,cx);
 if pass==1 {
    assert!(s.empty_index().is_none());
    eprintln!("Pinned outgoing links resolve from a blank tab OK");
 }
 assert_eq!(s.tabs[s.active].n.path,child);
 assert_eq!(s.outgoing_tab().unwrap().n.path,parent);
 eprintln!("P1 route {} OK",pass+1);
 session::check_route(&route,&originals,&files,child,&checked);
 let complete=session.finish();
 if complete{session.preserve_pair(lab.path(),&originals,&files);}
 if pass==1 && !complete {pane_step=0;note_plus=None;}
 phase=if complete{530}else if pass==0{500}else{470};return false
 }
 _=>unreachable!()
 }
 if !send.is_empty(){session.send(stage,send,w);}
 phase+=1;cx.notify();return false
 }
 if (238..250).contains(&phase)||(256..268).contains(&phase){
                                let late=phase>=256;
                                let stage=phase-if late{256}else{238};
                                let size=[100usize,10000,100000][stage/4];
                                let repeat=stage%4>=2;
                                if phase%2==0{
                                    if !repeat{
                                        let root=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/generated").join(size.to_string());
                                        bench=Some(std::sync::Arc::new(vault::Vault::open(&root).unwrap()));
                                    }
                                    let term=if late{
                                        let seed=(0..size).fold(42u32,|seed,_|seed.wrapping_mul(1664525).wrapping_add(1013904223));
                                        format!("\"Сектор {seed}\"")
                                    }else{"маяк".into()};
                                    s.q.update(cx,|q,cx|q.set_value(term.clone(),w,cx));
                                    s.term=term;
                                    s.case_sensitive=false;
                                    TIMING.set(Some(Timing{id:s.query_id+1,size,repeat,late,started:std::time::Instant::now(),first:None}));
                                    s.refresh_from(bench.clone().unwrap(),cx);
                                }else{
                                    let Some(result)=&s.results else{return false};
                                    assert!(TIMING.with_borrow(Option::is_none));
                                    assert_eq!(result.files,1);
                                    let page=if late{size-1}else{0};assert_eq!(result.groups[0].path,format!("Book{:03}/Page{page:06}.md",page/1000));
                                    assert_eq!(s.search_index.stats().indexed,size);
                                    if repeat{assert!(s.search_index.stats().reads<size)}
                                }
                                phase+=1;
                                if phase==250{phase=256}else if phase==268{phase=113}
                                return false
                            }
                            if phase==113{
                                eprintln!("Native editor completed at tick {tick}");
                                PASSED.store(true, Ordering::SeqCst);
                                w.remove_window();
                                return true;
                            }
                            if phase == 21 {
                                assert_eq!(s.term, "task-todo:маяк", "Creating a folder must preserve the active query");
                            }
                            if phase > 0 {
                                let Some(results) = &s.results else {
                                    return false;
                                };
                                match phase {
                                    32 if s.term=="маяк" && !s.tags.as_ref().unwrap().loading && s.pictures.dimensions("образец.svg")==Some((80,32))=>{
                                        let image=s.page.iter().find_map(|l|l.picture.as_ref()).unwrap();
                                        assert_eq!(image.size,Some((64,None)));
                                        let file=lab.path().join("образец.svg");
                                        let svg=fs::read_to_string(&file).unwrap();
                                        fs::write(file,svg.replace("width=\"80\"","width=\"120\"")).unwrap();
                                        phase=41;
                                    }
                                    41 if s.pictures.dimensions("образец.svg")==Some((120,32))=>{
                                        fs::copy(originals.join("образец.svg"),lab.path().join("образец.svg")).unwrap();
                                        phase=42;
                                    }
                                    42 if s.pictures.dimensions("образец.svg")==Some((80,32))=>{
                                        s.action(Cmd::Link("Обзор.md".into(),"образец.svg|64".into()),w,cx);
                                        assert_eq!(s.zoom.as_deref(),Some("образец.svg"));
                                        assert_eq!(s.tabs[s.active].n.path,"Обзор.md");
                                        s.show_picture(None,w,cx);
                                        assert!(s.zoom.is_none() && s.preview());
                                        let rows=&s.tags.as_ref().unwrap().rows;
                                        assert_eq!(rows.len(),3);
                                        assert!(rows.iter().any(|r|r.name=="город"&&r.branch&&r.count==1));
                                        assert!(s.tabs.iter().all(|t|t.n.path!="Проекты/А.md"));
                                        let path=lab.path().join("Проекты/А.md");
                                        let text=fs::read_to_string(&path).unwrap();
                                        fs::write(&path,text.replace("Маяк СЕВЕР","Новая строка ![[../образец.svg|26]] **вид** ![12x8](../образец.svg) #внешний")).unwrap();
                                        phase=37;
                                    }
                                    37 if s.page.iter().any(|l|l.depth==1 && l.text.contains("Новая строка")) && results.total==2=>{
                                        assert_eq!(s.term,"маяк");
                                        let row=s.page.iter().find(|l|l.depth==1 && l.text.contains("Новая строка")).unwrap();
                                        let images=row.spans.iter().filter_map(|(_,span)|match span {vault::Inline::Picture(pic)=>Some(pic.size),_=>None}).collect::<Vec<_>>();
                                        assert_eq!(images,[Some((26,None)),Some((12,Some(8)))]);
                                        assert!(s.tags.as_ref().unwrap().rows.iter().any(|r|r.name=="внешний"));
                                        assert_eq!(fs::read(lab.path().join("Обзор.md")).unwrap(),fs::read(originals.join("Обзор.md")).unwrap());
                                        fs::copy(originals.join("Проекты/А.md"),lab.path().join("Проекты/А.md")).unwrap();
                                        phase=38;
                                    }
                                    38 if s.page.iter().any(|l|l.depth==1 && l.text.contains("Маяк СЕВЕР")) && results.total==3=>{
                                        assert!(!s.tags.as_ref().unwrap().rows.iter().any(|r|r.name=="внешний"));
                                        s.select_tag("город",false,w,cx);
                                        phase=33;
                                    }
                                    33=>{
                                        assert_eq!(s.term,"tag:#город");
                                        assert_eq!(results.groups[0].path,"Проекты/А.md");
                                        assert_eq!(results.groups[0].lines[0].row,2);
                                        s.select_tag("проба",true,w,cx);
                                        phase=34;
                                    }
                                    34=>{
                                        assert_eq!(s.term,"tag:#город tag:#проба");
                                        assert_eq!(results.files,0);
                                        s.select_tag("город",true,w,cx);
                                        phase=35;
                                    }
                                    35=>{
                                        assert_eq!(s.term,"tag:#проба");
                                        assert_eq!(results.groups[0].path,"Обзор.md");
                                        let path=lab.path().join("Обзор.md");
                                        let raw=fs::read_to_string(&path).unwrap();
                                        fs::write(&path,format!("{raw}\n#город/тест #новая")).unwrap();
                                        assert!(s.sync(w,cx));
                                        let rows=&s.tags.as_ref().unwrap().rows;
                                        assert!(rows.iter().any(|r|r.name=="город" && r.count==2));
                                        assert!(rows.iter().any(|r|r.name=="новая"));
                                        fs::write(&path,raw).unwrap();
                                        assert!(s.sync(w,cx));
                                        let rows=&s.tags.as_ref().unwrap().rows;
                                        assert_eq!(rows.len(),3);
                                        assert!(rows.iter().any(|r|r.name=="город" && r.count==1));
                                        s.change_setting(super::settings::Setting::Tags,w,cx).unwrap();
                                        assert!(s.tags.is_none() && s.commands("Показать теги").is_empty());
                                        s.change_setting(super::settings::Setting::Tags,w,cx).unwrap();
                                        s.q.update(cx,|q,cx|q.set_value("маяк",w,cx));
                                        phase=1;
                                    }
                                    1 if s.term == "маяк" => {
                                        assert_eq!((results.total, results.files), (3, 2));
                                        let note=s.page.iter().position(|l|l.text=="Пример" && l.callout.as_ref().is_some_and(|c|c.kind=="note")).unwrap();
                                        assert_eq!(s.page[note+1].text,"Текст");
                                        assert_eq!(s.page[note+1].parent_callout,Some(note));
                                        let link=Cmd::Link("Обзор.md".into(),"А|проект".into());
                                        s.action(link.clone(),w,cx);
                                        let p=s.picker.as_ref().unwrap();
                                        assert_eq!(p.rows.len(),2);
                                        s.dismiss_picker(w,cx);
                                        assert_eq!(s.tabs[s.active].n.path,"Обзор.md");
                                        s.action(link,w,cx);
                                        let p=s.picker.as_mut().unwrap();
                                        p.index=p.rows.iter().position(|(path,_)|path=="Проекты/А.md").unwrap();
                                        s.picker_key(&gpui::KeyDownEvent{keystroke:Keystroke::parse("enter").unwrap(),is_held:false,prefer_character_input:false},w,cx);
                                        assert!(s.picker.is_none());
                                        assert_eq!(s.tabs[s.active].n.path,"Проекты/А.md");
                                        assert!(s.preview());
                                        s.action(Cmd::Outline,w,cx);
                                        let q=s.outline_panel.as_ref().unwrap();
                                        q.update(cx,|input,cx|input.set_value("разд",w,cx));
                                        s.outline_enter(w,cx);
                                        assert!(s.preview() && s.view_focus.is_focused(w),"immediate outline navigation failed: {}",s.status);
                                        phase=39;
                                    }
                                    39=>{
                                        assert!(s.preview() && s.view_focus.is_focused(w),"lost reading focus: {}",s.status);
                                        s.change_setting(super::settings::Setting::Outline,w,cx).unwrap();
                                        assert!(s.outline_panel.is_none() && s.commands("Показать структуру").is_empty());
                                        s.change_setting(super::settings::Setting::Outline,w,cx).unwrap();
                                        s.action(Cmd::GoBack, w, cx);
                                        assert_eq!(s.tabs[s.active].n.path, "Обзор.md");
                                        assert_eq!(s.q.read(cx).value().as_ref(), "маяк");
                                        s.q.update(cx, |q, cx| {
                                            q.set_value("task-todo:маяк", w, cx)
                                        });
                                        phase = 2;
                                    }
                                    2 if s.term == "task-todo:маяк" => {
                                        assert_eq!(results.total, 1);
                                        let task =
                                            s.page.iter().find_map(|r| r.task.clone()).unwrap();
                                        s.action(Cmd::ToggleTask(task), w, cx);
                                        phase = 3;
                                    }
                                    3 => {
                                        assert_eq!(results.total, 0);
                                        assert_eq!(s.term, "task-todo:маяк");
                                        assert_eq!(
                                            fs::read(lab.path().join("Обзор.md")).unwrap(),
                                            fs::read(originals.join("Обзор.md")).unwrap()
                                        );
                                        let old =
                                            fs::read_to_string(originals.join("Проекты/А.md"))
                                                .unwrap();
                                        assert_eq!(
                                            fs::read_to_string(lab.path().join("Проекты/А.md"))
                                                .unwrap(),
                                            old.replacen("- [ ]", "- [x]", 1)
                                        );
                                        s.action(Cmd::Open("Ёж 42.md".into()), w, cx);
                                        s.action(Cmd::Rename, w, cx);
                                        let input = s.rename.as_ref().unwrap().input.clone();
                                        assert_eq!(input.read(cx).value().as_ref(), "Ёж 42");
                                        input.update(cx, |q, cx| q.set_value("Ёж 43", w, cx));
                                        phase = 4;
                                    }
                                    4 => {
                                        s.action(Cmd::PlanMove, w, cx);
                                        phase=716;
                                    }
                                    716=>{
                                        assert_eq!(
                                            s.rename
                                                .as_ref()
                                                .unwrap()
                                                .plan
                                                .as_ref()
                                                .unwrap()
                                                .count(),
                                            1
                                        );
                                        phase = 5;
                                    }
                                    5 => {
                                        s.action(Cmd::ApplyMove(vault::LinkPolicy::Once), w, cx);
                                        phase=717;
                                    }
                                    717=>{
                                        assert_eq!(s.tabs[s.active].n.path, "Ёж 43.md");
                                        assert!(
                                            s.tabs
                                                .iter()
                                                .find(|t| t.n.path == "Обзор.md")
                                                .unwrap()
                                                .e
                                                .read(cx)
                                                .value()
                                                .contains("Ёж%2043.md")
                                        );
                                        s.action(Cmd::Rename, w, cx);
                                        s.rename
                                            .as_ref()
                                            .unwrap()
                                            .input
                                            .update(cx, |q, cx| q.set_value("Ёж 44", w, cx));
                                        s.action(Cmd::PlanMove, w, cx);
                                        phase=718;
                                    }
                                    718=>{
                                        s.action(Cmd::ApplyMove(vault::LinkPolicy::Skip), w, cx);
                                        phase=719;
                                    }
                                    719=>{
                                        assert_eq!(s.tabs[s.active].n.path, "Ёж 44.md");
                                        let parent = fs::read_to_string(originals.join("Обзор.md"))
                                            .unwrap()
                                            .replace("Ёж%2042.md", "Ёж%2043.md");
                                        assert_eq!(
                                            fs::read_to_string(lab.path().join("Обзор.md"))
                                                .unwrap(),
                                            parent
                                        );
                                        s.action(Cmd::UndoMove, w, cx);
                                        phase=720;
                                    }
                                    720=>{
                                        assert_eq!(s.tabs[s.active].n.path, "Ёж 43.md");
                                        assert_eq!(
                                            fs::read(lab.path().join("Ёж 43.md")).unwrap(),
                                            fs::read(originals.join("Ёж 42.md")).unwrap()
                                        );
                                        s.action(Cmd::Graph(false), w, cx);
                                        phase = 6;
                                    }
                                    6 => {
                                        let graph = s.graph.as_ref().unwrap();
                                        if graph.index.is_none() {
                                            return false;
                                        }
                                        assert_eq!(graph.layout.nodes.len(), 7);
                                        assert_eq!(graph.layout.edges.len(), 5);
                                        s.action(
                                            Cmd::GraphControl(super::graph::Control::Local),
                                            w,
                                            cx,
                                        );
                                        phase = 7;
                                    }
                                    7 => {
                                        let graph = s.graph.as_ref().unwrap();
                                        if graph.layout.nodes.len() != 2 {
                                            return false;
                                        }
                                        let index = graph.index.as_ref().unwrap();
                                        assert!(
                                            graph
                                                .layout
                                                .nodes
                                                .iter()
                                                .any(|v| index.nodes[v.id].path == "Ёж 43.md")
                                        );
                                        s.action(Cmd::Open("Обзор.md".into()), w, cx);
                                        assert!(s.graph.is_none());
                                        assert_eq!(s.tabs[s.active].n.path, "Обзор.md");
                                        assert!(s.graph_tab.is_some());
                                        s.action(Cmd::ResumeGraph, w, cx);
                                        phase = 8;
                                    }
                                    8 => {
                                        let graph = s.graph.as_ref().unwrap();
                                        assert_eq!(
                                            graph.options.local.as_deref(),
                                            Some("Ёж 43.md")
                                        );
                                        assert_eq!(graph.layout.nodes.len(), 2);
                                        s.action(
                                            Cmd::GraphControl(super::graph::Control::Animate),
                                            w,
                                            cx,
                                        );
                                        phase = 9;
                                    }
                                    9 => {
                                        s.action(Cmd::Close, w, cx);
                                        assert!(s.graph.is_none() && s.graph_tab.is_none());
                                        w.on_next_frame(move |w, _| {
                                            w.on_next_frame(move |w, cx| key("ctrl-,", w, cx))
                                        });
                                        phase = 10;
                                    }
                                    10 => {
                                        let Some(settings) = s.preferences_window else {
                                            return false;
                                        };
                                        assert_ne!(
                                            settings.window_id(),
                                            w.window_handle().window_id()
                                        );
                                        let screen = settings
                                            .update(cx, |_, other, cx| {
                                                other.display(cx).unwrap().id()
                                            })
                                            .unwrap();
                                        assert_eq!(screen, w.display(cx).unwrap().id());
                                        let rows = super::settings::GENERAL_ROWS.get();
                                        assert!(waiting < 70, "Settings controls not reachable: {rows:08b}");
                                        match rows {
                                            15 => {
                                                settings.update(cx, |_, other, _| other.resize(gpui::size(gpui::px(570.), gpui::px(520.)))).unwrap();
                                                return false;
                                            }
                                            255 => eprintln!("Settings language, Store and both MCP modes reachable in normal and compact windows OK"),
                                            _ => return false,
                                        }
                                        let original =
                                            s.tabs[s.active].e.read(cx).value().to_string();
                                        let before=s.tabs[s.active].e.read(cx).selections();
                                        let live=s.workspace.live;
                                        for expected in [!live,live] {
                                            s.change_setting(super::settings::Setting::Live,w,cx).unwrap();
                                            assert_eq!(s.v.workspace().unwrap().live,expected);
                                            assert_eq!(s.tabs[s.active].e.read(cx).selections(),before);
                                            assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),original);
                                        }
                                        s.change_setting(super::settings::Setting::Numbers, w, cx)
                                            .unwrap();
                                        assert_eq!(
                                            s.v.workspace().unwrap().numbers,
                                            s.workspace.numbers
                                        );
                                        assert_eq!(
                                            s.tabs[s.active].e.read(cx).value().as_ref(),
                                            original
                                        );
                                        settings
                                            .update(cx, |_, other, _| other.remove_window())
                                            .unwrap();
                                        phase = 11;
                                    }
                                    11 => {
                                        s.action(Cmd::Menu, w, cx);
                                        assert!(s.tab_menu);
                                        s.action(Cmd::Pin, w, cx);
                                        assert!(s.tabs[s.active].pinned);
                                        s.action(Cmd::Bookmark, w, cx);
                                        s.action(Cmd::ManageMark(super::mark_edit::Action::Apply),w,cx);
                                        assert!(
                                            vault::Vault::open(lab.path())
                                                .unwrap()
                                                .workspace()
                                                .unwrap()
                                                .bookmarks
                                                .contains("Обзор.md")
                                        );
                                        s.action(Cmd::Open("Ёж 43.md".into()), w, cx);
                                        s.action(Cmd::CloseOthers, w, cx);
                                        assert_eq!(s.tabs.len(), 2);
                                        assert_eq!(s.tabs[s.active].n.path, "Ёж 43.md");
                                        use super::hotkeys::{Command,Change};
                                        let quick=Command::lookup(&Cmd::Quick).unwrap();
                                        s.bind_key(quick, Change::Add("F6".into()), cx).unwrap();
                                        assert_eq!(s.v.workspace().unwrap().hotkeys["quick"], ["Ctrl+O","F6"]);
                                        w.on_next_frame(move|w,cx|key("f6",w,cx));
                                        phase=12;
                                    }
                                    12 => {
                                        let p=s.picker.as_ref().expect("custom key opens switcher");
                                        p.input.update(cx,|i,cx|i.set_value("Карта",w,cx));
                                        phase=13;
                                    }
                                    13 => {
                                        let p=s.picker.as_ref().unwrap();
                                        if p.rows.len()!=1{return false}
                                        assert!(matches!(&p.rows[0].1,Cmd::Open(path) if path=="Обзор.md"));
                                        w.on_next_frame(move|w,cx|key("ctrl-alt-enter",w,cx));
                                        phase=14;
                                    }
                                    14 => {
                                        assert!(s.picker.is_none());
                                        assert_eq!(s.selected_link(false).unwrap().path(s),"Обзор.md");
                                        assert_eq!(s.q.read(cx).value().as_ref(),"task-todo:маяк");
                                        assert_eq!(s.split.as_ref().unwrap().state.selected,"Ёж 43.md");
                                        assert_eq!(s.tabs.len(),2);
                                        s.action(Cmd::MergeGroups,w,cx);
                                        assert!(s.split.is_none());
                                        assert_eq!(s.selected_link(false).unwrap().path(s),"Обзор.md");
                                        s.action(Cmd::Close,w,cx);
                                        s.open("Обзор.md".into(),w,cx);
                                        assert!(s.tabs[s.active].pinned);
                                        s.action(Cmd::Palette,w,cx);
                                        let p=s.picker.as_ref().unwrap();
                                        p.input.update(cx,|i,cx|i.set_value("F6",w,cx));
                                        phase=15;
                                    }
                                    15 => {
                                        let p=s.picker.as_ref().unwrap();
                                        assert_eq!(p.rows.iter().filter(|(_, cmd)| matches!(cmd, Cmd::Quick)).count(), 1);
                                        assert!(matches!(p.rows[0].1,Cmd::Quick), "Exact F6 binding must rank first");
                                        w.on_next_frame(move|w,cx|key("escape",w,cx));
                                        phase=16;
                                    }
                                    16 => {
                                        assert!(s.picker.is_none());
                                        assert_eq!(s.q.read(cx).value().as_ref(),"task-todo:маяк");
                                        s.widths=[269,250];
                                        s.tabs[s.active].reading_scroll.set_offset(gpui::point(gpui::px(0.),gpui::px(-84.)));
                                        s.right=false;
                                        s.collapsed.insert("Проекты/".into());
                                        s.tabs[s.active].e.update(cx,|e,cx|e.set_selected_range_with_direction(0..3,true,cx));
                                        s.action(Cmd::Layouts,w,cx);
                                        s.manager.as_ref().unwrap().name.update(cx,|q,cx|q.set_value("Чтение",w,cx));
                                        s.action(Cmd::SaveLayout,w,cx);
                                        assert!(s.layouts.named["Чтение"].reading);
                                        assert_eq!(s.layouts.named["Чтение"].tabs[s.active].reading_y,-84);
                                        s.action(Cmd::DismissLayouts,w,cx);
                                        s.action(Cmd::Read,w,cx);
                                        s.action(Cmd::ToggleRight,w,cx);
                                        s.action(Cmd::Open("Ёж 43.md".into()),w,cx);
                                        assert!(s.preview() && !s.page.is_empty());
                                        s.action(Cmd::Read,w,cx);
                                        assert!(!s.preview());
                                        s.open("Обзор.md".into(),w,cx);
                                        assert!(!s.preview());
                                        s.action(Cmd::Read,w,cx);
                                        s.open("Ёж 43.md".into(),w,cx);
                                        assert!(!s.preview());
                                        s.action(Cmd::Bookmarks,w,cx);
                                        s.action(Cmd::Graph(true),w,cx);
                                        s.action(Cmd::GraphControl(super::graph::Control::Tags),w,cx);
                                        s.action(Cmd::GraphControl(super::graph::Control::Depth(1)),w,cx);
                                        s.action(Cmd::GraphControl(super::graph::Control::Zoom(1.25)),w,cx);
                                        s.graph.as_ref().unwrap().query.update(cx,|q,cx|q.set_value("Ёж",w,cx));
                                        assert!(s.save_session(w,cx));
                                        s.action(Cmd::Layouts,w,cx);
                                        s.manager.as_ref().unwrap().name.update(cx,|q,cx|q.set_value("Правка",w,cx));
                                        s.action(Cmd::SaveLayout,w,cx);
                                        assert_eq!(s.layouts.named.len(),2);
                                        s.tabs[s.active].e.update(cx,|e,cx|e.insert("локально ",w,cx));
                                        s.action(Cmd::LoadLayout("Чтение".into()),w,cx);
                                        assert!(fs::read_to_string(lab.path().join("Ёж 43.md")).unwrap().contains("локально "));
                                        assert!(s.preview() && !s.right && !s.bookmarks);
                                        assert_eq!(s.tabs[s.active].n.path,"Обзор.md");
                                        assert!(s.tabs[s.active].pinned);
                                        assert_eq!(s.tabs[s.active].reading_scroll.offset().y,gpui::px(-84.));
                                        let editor=s.tabs[s.active].e.read(cx);
                                        assert_eq!(editor.selected_range(),0..3);
                                        assert!(editor.is_selection_reversed());
                                        s.widths=[200,200];
                                        s.v=vault::Vault::open(lab.path()).unwrap().into();
                                        s.startup(w,cx);
                                        assert!(s.right && s.bookmarks && !s.preview());
                                        assert_eq!(s.tabs[s.active].n.path,"Ёж 43.md");
                                        assert_eq!(s.widths,[269,250]);
                                        assert!(s.collapsed.contains("Проекты/"));
                                        assert_eq!(s.term,"task-todo:маяк");
                                        assert_eq!(s.tabs.len(),2);
                                        let graph=s.graph.as_ref().unwrap().state(true,cx);
                                        assert_eq!(graph.options.depth,2);
                                        assert!(graph.options.tags);
                                        assert_eq!(graph.options.local.as_deref(),Some("Ёж 43.md"));
                                        assert_eq!(graph.options.query,"Ёж");
                                        assert_eq!(graph.zoom,1.25);
                                        assert_eq!(s.tabs[s.active].e.read(cx).selected_range(),0..0);
                                        fs::remove_file(lab.path().join("Ёж 43.md")).unwrap();
                                        s.v=vault::Vault::open(lab.path()).unwrap().into();
                                        s.startup(w,cx);
                                        assert_eq!(s.tabs.len(),1);
                                        assert_eq!(s.tabs[s.active].n.path,"Обзор.md");
                                        assert!(s.preview() && !s.page.is_empty());
                                        assert!(!lab.path().join("Ёж 43.md").exists());
                                        assert!(s.graph.is_none() && s.graph_tab.is_none());
                                        let mut other=s.layouts.clone();
                                        other.named.clear();
                                        other.shortcuts.clear();
                                        other.command_ids.clear();
                                        s.v.save_layouts(&s.layouts,&other).unwrap();
                                        assert!(!s.save_session(w,cx));
                                        assert!(s.layout_error.is_some());
                                        assert_eq!(s.v.layouts().unwrap(),other);
                                        s.layout_error=None;
                                        s.action(Cmd::NewFolder,w,cx);
                                        s.picker.as_ref().unwrap().input.update(cx,|i,cx|i.set_value("LabTemplates",w,cx));
                                        phase=20;
                                    }
                                    20=>{
                                        w.on_next_frame(move|w,cx|key("enter",w,cx));
                                        phase=21;
                                    }
                                    21=>{
                                        assert!(lab.path().join("LabTemplates").is_dir());
                                        assert!(s.v.tree(&Default::default(),0).contains(&"LabTemplates/".into()));
                                        s.action(Cmd::Quick,w,cx);
                                        s.picker.as_ref().unwrap().input.update(cx,|i,cx|i.set_value("LabTemplates/Проба",w,cx));
                                        phase=22;
                                    }
                                    22=>{
                                        w.on_next_frame(move|w,cx|key("shift-enter",w,cx));
                                        phase=23;
                                    }
                                    23=>{
                                        assert_eq!(s.tabs[s.active].n.path,"LabTemplates/Проба.md");
                                        assert!(!s.preview());
                                        assert!(s.tabs.iter().any(|t|t.n.path=="Обзор.md" && t.reading));
                                        s.tabs[s.active].e.update(cx,|e,cx|e.insert("{{title}} · {{date:YYYYMMDD}} · {{time:HH:mm}}",w,cx));
                                        s.action(Cmd::Today,w,cx);
                                        let path=s.workspace.journal.examples().unwrap()[0].clone();
                                        assert_eq!(s.tabs[s.active].n.path,path);
                                        assert_eq!(fs::read(lab.path().join(&path)).unwrap().len(),0);
                                        s.action(Cmd::Templates,w,cx);
                                        assert!(s.status.contains("Выберите папку"));
                                        let mut settings=s.workspace.clone();
                                        settings.journal.library="LabTemplates".into();
                                        s.v.validate_journal(&settings.journal).unwrap();
                                        s.v.save_workspace(&s.workspace,&settings).unwrap();
                                        s.workspace=s.v.workspace().unwrap();
                                        s.tabs[s.active].e.update(cx,|e,cx|{
                                            e.insert("до OLD после",w,cx);
                                            e.set_selected_range(5..8,cx);
                                        });
                                        s.action(Cmd::Templates,w,cx);
                                        assert_eq!(s.picker.as_ref().unwrap().rows.len(),1);
                                        phase=17;
                                    }
                                    17=>{
                                        w.on_next_frame(move|w,cx|key("enter",w,cx));
                                        phase=18;
                                    }
                                    18=>{
                                        assert!(s.picker.is_none());
                                        let t=&s.tabs[s.active];
                                        let title=t.n.path.trim_end_matches(".md");
                                        let text=t.e.read(cx).value();
                                        assert!(text.starts_with(&format!("до {title} · {} · ",title.replace('-',""))),"{text}");
                                        assert!(text.ends_with(" после"));
                                        assert!(s.sync(w,cx));
                                        w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
                                        phase=19;
                                    }
                                    19=>{
                                        assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),"до OLD после");
                                        let count=s.tabs.len();
                                        s.action(Cmd::Today,w,cx);
                                        assert_eq!(s.tabs.len(),count);
                                        let path=lab.path().join(&s.tabs[s.active].n.path);
                                        assert_eq!(fs::read_to_string(path).unwrap(),"до OLD после");
                                        assert_eq!(s.term,"task-todo:маяк");
                                        s.change_setting(super::settings::Setting::Templates,w,cx).unwrap();
                                        assert!(!s.enabled(&Cmd::Templates));
                                        assert!(s.commands("Вставить шаблон").is_empty());
                                        s.tabs[s.active].e.update(cx, |e,cx| e.set_selected_range(5..8,cx));
                                        assert!(!s.commands("Callout").is_empty());
                                        s.action(Cmd::InsertCallout,w,cx);
                                        let editor=s.tabs[s.active].e.read(cx);
                                        assert_eq!(editor.value().as_ref(),"до \n> [!note]\n> OLD\n после");
                                        assert_eq!(editor.selected_range(),10..14);
                                        assert!(s.sync(w,cx));
                                        w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
                                        phase=40;
                                    }
                                    40=>{
                                        let editor=s.tabs[s.active].e.read(cx);
                                        assert_eq!(editor.value().as_ref(),"до OLD после");
                                        assert!(s.sync(w,cx));
                                        s.tabs[s.active].e.update(cx, |e,cx| e.set_selected_range(5..8,cx));
                                        phase=24;
                                    }
                                    24..=27=>{
                                        let tab=&s.tabs[s.active];
                                        let Some(counts)=tab.counts.as_ref().and_then(|c|c.result) else {return false;};
                                        let expected=match phase {
                                            24=>"OLD",
                                            25=>"до --- после",
                                            26=>"Извне LAB37 🧭",
                                            _=>"🧭",
                                        };
                                        assert_eq!(counts,vault::Counts::fragment(expected),"phase {phase}");
                                        match phase {
                                            24=>tab.e.update(cx,|e,cx|e.replace("---",w,cx)),
                                            25=>{
                                                let file=lab.path().join(&tab.n.path);
                                                assert!(s.sync(w,cx));
                                                assert_eq!(fs::read_to_string(&file).unwrap(),expected);
                                                fs::write(file,"Извне LAB37 🧭").unwrap();
                                                assert!(s.sync(w,cx));
                                            }
                                            26=>tab.e.update(cx,|e,cx|{
                                                let end=e.value().len();
                                                e.set_selected_range(end-4..end,cx);
                                            }),
                                            _=>{
                                                let file=lab.path().join(&tab.n.path);
                                                fs::write(&file,"Извне LAB37 🧭\nещё").unwrap();
                                                assert!(s.sync(w,cx));
                                                let e=&s.tabs[s.active].e;
                                                assert_eq!(e.read(cx).selected_value().as_ref(),"🧭");
                                                let reversed=vec![(0..10,true)];
                                                e.update(cx,|e,cx|e.set_selections(reversed,cx));
                                                fs::write(file,"Б\nИзвне LAB37 🧭\nещё").unwrap();
                                                assert!(s.sync(w,cx));
                                                let e=s.tabs[s.active].e.read(cx);
                                                assert_eq!(e.selections(),[(3..13,true)]);
                                                assert_eq!(e.selected_value().as_ref(),"Извне");
                                                s.change_setting(super::settings::Setting::Words,w,cx).unwrap();
                                                assert!(!s.workspace.words);
                                                s.open("Обзор.md".into(),w,cx);
                                                s.action(Cmd::Properties,w,cx);
                                                let n=&s.tabs[s.active].n;
                                                assert_eq!(vault::properties::fields(&n.text).unwrap().len(),4);
                                                s.action(Cmd::Property("custom".into(),vault::properties::Action::Value(0),n.path.clone(),n.rev.clone()),w,cx);
                                                let input=&s.picker.as_ref().unwrap().input;
                                                assert_eq!(input.read(cx).value().as_ref(),"007");
                                                input.update(cx,|q,cx|q.set_value("009",w,cx));
                                            }
                                        }
                                        phase+=1;
                                    }
                                    28=>{
                                        w.on_next_frame(move|w,cx|key("enter",w,cx));
                                        phase=29;
                                    }
                                    29=>{
                                        assert!(s.picker.is_none());
                                        let raw=fs::read_to_string(lab.path().join("Обзор.md")).unwrap();
                                        assert!(raw.contains("custom: \"009\" # сохранить"),"{raw}");
                                        s.q.update(cx,|q,cx|q.set_value("[custom:009]",w,cx));
                                        phase=31;
                                    }
                                    31 if s.term=="[custom:009]"=>{
                                        assert_eq!(results.files,1);
                                        assert_eq!(results.groups[0].path,"Обзор.md");
                                        assert_eq!(results.groups[0].lines[0].row,4);
                                        w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
                                        phase=30;
                                    }
                                    30=>{
                                        assert!(s.sync(w,cx));
                                        let file=lab.path().join("Обзор.md");
                                        let raw=fs::read_to_string(&file).unwrap();
                                        assert!(raw.contains("custom: \"007\" # сохранить"), "property undo preview={} editorFocus={} searchFocus={} inBuffer={} persisted009={}",s.preview(),s.tabs[s.active].e.read(cx).focus_handle(cx).is_focused(w),s.q.read(cx).focus_handle(cx).is_focused(w),s.tabs[s.active].e.read(cx).value().contains("007"),raw.contains("009"));
                                        s.check_reader_property_history(w,cx);
                                        assert_eq!(fs::read_to_string(&file).unwrap(),raw);
                                        let n=&s.tabs[s.active].n;
                                        s.action(Cmd::Property("date".into(),vault::properties::Action::Value(0),n.path.clone(),n.rev.clone()),w,cx);
                                        let input=&s.picker.as_ref().unwrap().input;
                                        input.update(cx,|q,cx|q.set_value("2026-02-29",w,cx));
                                        s.apply_property(w,cx);
                                        assert!(s.picker.as_ref().unwrap().error.contains("дата"));
                                        s.picker.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("2028-02-29",w,cx));
                                        let external=raw+"\nИзвне";
                                        fs::write(&file,&external).unwrap();
                                        s.apply_property(w,cx);
                                        assert!(s.picker.as_ref().unwrap().error.contains("изменилась"));
                                        assert_eq!(fs::read_to_string(file).unwrap(),external);
                                        s.dismiss_picker(w,cx);
                                        assert!(s.sync(w,cx));
                                        s.action(Cmd::AddProperty,w,cx);
                                        let p=s.picker.as_ref().unwrap();
                                        let super::picker::Mode::Property(edit)=&p.mode else{panic!()};
                                        p.input.update(cx,|q,cx|q.set_value("Код",w,cx));
                                        edit.extra.as_ref().unwrap().update(cx,|q,cx|q.set_value("003",w,cx));
                                        s.apply_property(w,cx);
                                        assert!(s.picker.is_none());
                                        let n=&s.tabs[s.active].n;
                                        assert!(n.text.contains("Код: \"003\"\n---"));
                                        s.action(Cmd::Property("Код".into(),vault::properties::Action::Rename,n.path.clone(),n.rev.clone()),w,cx);
                                        s.picker.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("custom",w,cx));
                                        s.apply_property(w,cx);
                                        assert!(s.picker.as_ref().unwrap().error.contains("уже есть"));
                                        s.picker.as_ref().unwrap().input.update(cx,|q,cx|q.set_value("Номер",w,cx));
                                        s.apply_property(w,cx);
                                        let n=&s.tabs[s.active].n;
                                        assert!(n.text.contains("Номер: \"003\""));
                                        s.action(Cmd::Property("Номер".into(),vault::properties::Action::Rename,n.path.clone(),n.rev.clone()),w,cx);
                                        s.delete_property(w,cx);
                                        s.apply_property(w,cx);
                                        assert!(s.picker.is_some());
                                        assert!(s.tabs[s.active].n.text.contains("Номер: \"003\""));
                                        s.delete_property(w,cx);
                                        assert!(s.picker.is_none());
                                        assert_eq!(fs::read_to_string(lab.path().join("Обзор.md")).unwrap(),external);
                                        s.open("LabTemplates/Проба.md".into(),w,cx);
                                        let original=s.tabs[s.active].n.text.clone();
                                        s.action(Cmd::AddProperty,w,cx);
                                        let p=s.picker.as_mut().unwrap();
                                        let super::picker::Mode::Property(edit)=&mut p.mode else {panic!()};
                                        edit.op=vault::properties::Action::Add(vault::properties::Format::Date);
                                        p.input.update(cx,|q,cx|q.set_value("day",w,cx));
                                        s.choose_property_value("2028-02-29",w,cx);
                                        s.apply_property(w,cx);
                                        assert_eq!(s.tabs[s.active].n.text,format!("---\nday: 2028-02-29\n---\n{original}"));
                                        assert_eq!(fs::read_to_string(lab.path().join("LabTemplates/Проба.md")).unwrap(),s.tabs[s.active].n.text);
                                        s.change_setting(super::settings::Setting::Properties,w,cx).unwrap();
                                        assert!(s.commands("Показать свойства").is_empty());
                                        s.layouts=s.v.layouts().unwrap();
                                        s.action(Cmd::Popout,w,cx);
                                        phase=70;
                                    }
                                    70=>{
                                        let Some(handle)=s.tabs[s.active].popout else{return false};
                                        assert!(s.preview() && !s.page.is_empty());
                                        assert_ne!(handle.window_id(),w.window_handle().window_id());
                                        let screen=w.display(cx).unwrap().id();
                                        let editor=s.tabs[s.active].e.clone();
                                        handle.update(cx,|_,other,cx|{
                                            assert_eq!(other.display(cx).unwrap().id(),screen);
                                            assert!(editor.read(cx).focus_handle(cx).is_focused(other));
                                            other.resize(gpui::size(gpui::px(630.),gpui::px(480.)));
                                            editor.update(cx,|e,cx|{
                                                e.set_selected_range(0..0,cx);
                                                e.insert("Маяк окна\n",other,cx)
                                            });
                                        }).unwrap();
                                        phase=71;
                                    }
                                    71 if s.page.iter().any(|r|r.text.contains("Маяк окна"))=>{
                                        let t=&s.tabs[s.active];
                                        assert!(t.e.read(cx).value().starts_with("Маяк окна"));
                                        let handle=t.popout.unwrap();
                                        let editor=t.e.clone();
                                        let expected=editor.read(cx).value();
                                        eprintln!("Popout emphasis scheduled bytes {}, selection {:?}",expected.len(),editor.read(cx).selected_range());
                                        handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|{
                                            let state=editor.read(cx);
                                            let value=state.value();
                                            eprintln!("Popout emphasis frame bytes {}, original suffix {}, original prefix {}, selection {:?}, composing {}, focus {}",value.len(),value.ends_with(expected.as_ref()),value.starts_with(expected.as_ref()),state.selected_range(),state.is_composing(),state.focus_handle(cx).is_focused(other));
                                            assert!(value==expected);
                                            editor.update(cx,|e,cx|e.set_selected_range(0.."Маяк".len(),cx));
                                            let before=editor.read(cx).value();
                                            assert!(before.starts_with("Маяк окна"));
                                            key("ctrl-i",other,cx);
                                            let after=editor.read(cx).value();
                                            eprintln!("Popout emphasis dispatch bytes {} -> {}, selection {:?}",before.len(),after.len(),editor.read(cx).selected_range());
                                            assert!(after.as_ref()==before.replacen("Маяк","*Маяк*",1));
                                        })).unwrap();
                                        phase=90;
                                    }
                                    90 if s.page.iter().any(|r|r.formats.contains(&(0.."Маяк".len(),vault::Format::Emphasis)))=>{
                                        let t=&s.tabs[s.active];
                                        eprintln!("Popout emphasis preview bytes {}, selection {:?}",t.e.read(cx).text().len(),t.e.read(cx).selected_range());
                                        assert!(t.e.read(cx).value().starts_with("*Маяк* окна"));
                                        let handle=t.popout.unwrap();
                                        handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-i",other,cx))).unwrap();
                                        phase=91;
                                    }
                                    91=>{
                                        let t=&s.tabs[s.active];
                                        assert!(t.e.read(cx).value().starts_with("Маяк окна"));
                                        let handle=t.popout.unwrap();
                                        t.e.update(cx,|e,cx|e.set_selected_range(0..0,cx));
                                        assert!(s.save_session(w,cx));
                                        let stored=s.layouts.last.as_ref().unwrap();
                                        assert!(stored.tabs[s.active].detached);
                                        let bounds=stored.tabs[s.active].window.as_ref().unwrap();
                                        assert_eq!(bounds.display,stored.window.as_ref().unwrap().display);
                                        assert!(bounds.size[0].abs_diff(630)<=2 && bounds.size[1].abs_diff(480)<=2,"{bounds:?}");
                                        let editor=s.tabs[s.active].e.clone();
                                        handle.update(cx,|_,other,_|{
                                            other.on_next_frame(move|other,cx|{
                                                editor.update(cx,|e,cx|e.insert("сразу ",other,cx));
                                                key("ctrl-w",other,cx);
                                            });
                                        }).unwrap();
                                        phase=72;
                                    }
                                    72 if s.tabs[s.active].popout.is_none()=>{
                                        let t=&s.tabs[s.active];
                                        assert!(t.n.text.contains("сразу "));
                                        assert_eq!(fs::read_to_string(lab.path().join(&t.n.path)).unwrap(),t.n.text);
                                        s.apply_layout(s.layouts.last.clone().unwrap(),w,cx);
                                        phase=73;
                                    }
                                    73 if s.tabs[s.active].popout.is_some()=>{
                                        assert!(s.preview());
                                        let old=s.layouts.last.as_ref().unwrap().tabs[s.active].window.as_ref().unwrap();
                                        let new=s.tabs[s.active].popout.unwrap().update(cx,|_,other,cx|super::placement::capture(other,cx)).unwrap().unwrap();
                                        assert_eq!(old.display,new.display);
                                        for i in 0..2{
                                            assert!(old.size[i].abs_diff(new.size[i])<=2,"{old:?} -> {new:?}");
                                            assert!(old.offset[i].abs_diff(new.offset[i])<=2,"{old:?} -> {new:?}");
                                        }
                                        s.action(Cmd::Read,w,cx);
                                        assert!(s.tabs[s.active].popout.is_none() && !s.preview());
                                        fs::write(lab.path().join("Window.md"),"initial").unwrap();
                                        s.v=vault::Vault::open(lab.path()).unwrap().into();
                                        s.open_in_window("Window.md".into(),w,cx);
                                        phase=74;
                                    }
                                    74=>{
                                        let t=s.tabs.iter().find(|t|t.n.path=="Window.md").unwrap();
                                        let Some(handle)=t.popout else{return false};
                                        assert_eq!(s.tabs[s.active].n.path,"LabTemplates/Проба.md");
                                        s.action(Cmd::ToWindow(handle),w,cx);
                                        assert!(s.preview());
                                        assert_eq!(s.window_tab(handle).unwrap().n.path,"LabTemplates/Проба.md");
                                        handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-tab",other,cx))).unwrap();
                                        phase=76;
                                    }
                                    76=>{
                                        let handle=s.tabs[s.active].popout.unwrap();
                                        assert_eq!(s.window_tab(handle).unwrap().n.path,"Window.md");
                                        assert!(waiting<35,"popout step {pop_step}");
                                        match pop_step {
                                            0=>{
                                                handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-t",other,cx))).unwrap();
                                                pop_step+=1;return false
                                            }
                                            1=>{
                                                assert_eq!(s.window_blanks[&handle.window_id()],[true]);
                                                let Some(input)=WINDOW_SEARCH.with_borrow(|p|p.clone())else{return false};
                                                handle.update(cx,|_,other,cx|{
                                                    assert!(input.read(cx).focus_handle(cx).is_focused(other));
                                                    other.on_next_frame(move|other,cx|input.update(cx,|q,cx|q.replace_all("Window",other,cx)));
                                                }).unwrap();
                                                pop_step+=1;return false
                                            }
                                            2=>{
                                                if !WINDOW_FIRST.with_borrow(|p|p.as_deref()==Some("Window.md")){return false}
                                                handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("enter",other,cx))).unwrap();
                                                pop_step+=1;return false
                                            }
                                            3=>{
                                                assert_eq!(s.window_blanks[&handle.window_id()],[false]);
                                                assert_eq!(s.window_tabs(handle).len(),2);
                                                s.action(Cmd::NewTab,w,cx);
                                                s.action(Cmd::ToWindow(handle),w,cx);
                                                assert!(s.empty_tabs.is_empty());
                                                assert_eq!(s.window_blanks[&handle.window_id()],[false,true]);
                                                pop_step+=1;return false
                                            }
                                            _=>{}
                                        }
                                        let original=s.tabs.iter().map(|t|t.n.path.clone()).collect::<Vec<_>>();
                                        let first=s.window_tab(handle).unwrap().e.entity_id();
                                        let last=s.tabs[s.active].e.entity_id();
                                        assert_eq!(s.window_tabs(handle)[0].e.entity_id(),first);
                                        s.reorder_window(handle,first,None,cx);
                                        assert_eq!(s.window_tabs(handle)[0].e.entity_id(),last);
                                        s.reorder_window(handle,first,Some(last),cx);
                                        assert_eq!(s.window_tabs(handle)[0].e.entity_id(),first);
                                        assert_eq!(original,s.tabs.iter().map(|t|t.n.path.clone()).collect::<Vec<_>>());
                                        assert!(s.save_session(w,cx));
                                        let stored=s.v.layouts().unwrap().last.unwrap();
                                        let leader=stored.tabs[s.active].window_tab.unwrap();
                                        assert_eq!(stored.tabs[leader].path,"Window.md");
                                        assert_eq!(stored.window_blanks[&leader],[false,true]);
                                        assert_eq!(stored.tabs[leader].window_tab,Some(leader));
                                        assert_eq!(stored.tabs[leader].window_order,Some(0));
                                        assert_eq!(stored.tabs[s.active].window_order,Some(1));
                                        handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-shift-w",other,cx))).unwrap();
                                        phase=80;
                                    }
                                    80 if s.tabs.iter().all(|t|t.popout.is_none())=>{
                                        let stored=s.v.layouts().unwrap().last.unwrap();
                                        s.apply_layout(stored,w,cx);
                                        phase=77;
                                    }
                                    77 if s.tabs[s.active].popout.is_some()=>{
                                        let handle=s.tabs[s.active].popout.unwrap();
                                        let t=s.window_tabs(handle)[0];
                                        assert_eq!(t.n.path,"Window.md");
                                        let editor=t.e.clone();
                                        // Returning the last blank selects its immediate left neighbour.
                                        if (6..=8).contains(&pop_step) {
                                            assert_eq!(s.window_tab(handle).unwrap().n.path,"LabTemplates/Проба.md");
                                        } else {
                                            assert_eq!(s.window_tab(handle).unwrap().e,editor,"restored blank step {pop_step}");
                                        }
                                        assert!(waiting<55,"restored blank step {pop_step}");
                                        if pop_step==4{
                                            assert_eq!(s.window_blanks[&handle.window_id()],[false,true]);
                                            handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-w",other,cx))).unwrap();
                                            pop_step+=1;return false
                                        }
                                        if pop_step==5{
                                            assert_eq!(s.window_blanks[&handle.window_id()],[true]);
                                            let Some(pos)=TREE_POINTS.with_borrow(|p|p.get(&80212).copied()) else{return false};
                                            handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|live_click(pos,false,other,cx))).unwrap();
                                            pop_step+=1;return false
                                        }
                                        if pop_step==6{
                                            if s.empty_index().is_none(){return false}
                                            assert!(!s.window_blanks.contains_key(&handle.window_id()));
                                            assert_eq!(s.window_tabs(handle).len(),2);
                                            #[cfg(windows)]
                                            {
                                                TREE_POINTS.with_borrow_mut(|p|{p.remove(&80213);});
                                                handle.update(cx,|_,other,_|other.activate_window()).unwrap();
                                            }
                                            #[cfg(not(windows))]
                                            {
                                                s.action(Cmd::Close,w,cx);
                                                // The Windows drag round trip selects the first editor.
                                                // Restore the same selection with the keyboard on Unix.
                                                handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-shift-tab",other,cx))).unwrap();
                                                pop_step=9;
                                            }
                                            #[cfg(windows)]
                                            {pop_step+=1;}
                                            return false
                                        }
                                        if let Some(p) = &s.picker {
                                            assert!(matches!(p.mode, crate::picker::Mode::Quick));
                                            w.on_next_frame(move |w,cx| key("escape",w,cx));
                                            return false;
                                        }
                                        #[cfg(windows)]
                                        match pop_step {
                                            7=>{
                                                let Some(from)=TREE_POINTS.with_borrow(|p|p.get(&80201).copied()) else{return false};
                                                if !s.strips[0].scroll.bounds().contains(&from){return false;}
                                                let row=&s.window_rows[&handle.window_id()].scroll;
                                                let second=row.bounds_for_item(1).unwrap();
                                                let to=handle.update(cx,|_,child,_|child.bounds().origin).unwrap()-w.bounds().origin+
                                                    gpui::point(second.left()+gpui::px(5.),second.center().y)+row.offset();
                                                if super::tabs::destination(w,to,cx).is_none_or(|d|d.window_id()!=handle.window_id()){
                                                    handle.update(cx,|_,other,_|other.activate_window()).unwrap();
                                                    return false;
                                                }
                                                empty_groups::drag(from,to,w);
                                                pop_step+=1;return false
                                            }
                                            8=>{
                                                if !s.empty_tabs.is_empty(){return false}
                                                assert_eq!(s.window_blanks[&handle.window_id()],[true]);
                                                assert_eq!(s.window_rows[&handle.window_id()].slots.before(1),0..1);
                                                handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-1",other,cx))).unwrap();
                                                pop_step+=1;return false
                                            }
                                            9=>{
                                                assert_eq!(s.window_blanks[&handle.window_id()],[false]);
                                                assert_eq!(s.window_tab(handle).unwrap().e,editor);
                                                handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-tab",other,cx))).unwrap();
                                                pop_step+=1;return false
                                            }
                                            10=>{
                                                assert_eq!(s.window_blanks[&handle.window_id()],[true]);
                                                let Some(from)=TREE_POINTS.with_borrow(|p|p.get(&80213).copied()) else{return false};
                                                let row=&s.window_rows[&handle.window_id()].scroll;
                                                let to=gpui::point(row.bounds().left()+gpui::px(3.),row.bounds().center().y);
                                                handle.update(cx,|_,child,_|empty_groups::drag(from,to,child)).unwrap();
                                                pop_step+=1;return false
                                            }
                                            11=>{
                                                if s.window_rows[&handle.window_id()].slots.before(0)!=(0..1){return false}
                                                let Some(from)=TREE_POINTS.with_borrow(|p|p.get(&80213).copied()) else{return false};
                                                let row=&s.strips[0].scroll;
                                                let target=w.bounds().origin+gpui::point(row.bounds().left()+gpui::px(3.),row.bounds().center().y);
                                                w.activate_window();
                                                handle.update(cx,|_,child,_|empty_groups::drag(from,target-child.bounds().origin,child)).unwrap();
                                                pop_step+=1;return false
                                            }
                                            12=>{
                                                if s.empty_index().is_none(){return false}
                                                assert_eq!(s.empty_tabs,[true]);
                                                if let Some(p) = &s.picker {
                                                    assert!(matches!(p.mode, crate::picker::Mode::Quick));
                                                    s.dismiss_picker(w,cx);
                                                }
                                                assert_eq!(s.empty_slots.tail(s.group_tabs().len()),1);
                                                assert_eq!(s.window_rows[&handle.window_id()].slots,vault::EmptySlots::default());
                                                eprintln!("Window blank middle, Ctrl+Tab, local reorder, main row position OK");
                                                assert!(!s.window_blanks.contains_key(&handle.window_id()));
                                                assert_eq!(s.window_tabs(handle).len(),2);
                                                assert_eq!(s.window_tab(handle).unwrap().e,editor);
                                                s.action(Cmd::Close,w,cx);
                                                eprintln!("Blank tab mouse drag main -> popout -> main OK");
                                                pop_step+=1;return false
                                            }
                                            _=>{}
                                        }
                                        handle.update(cx,|_,other,cx|{
                                            assert!(editor.read(cx).focus_handle(cx).is_focused(other));
                                            eprintln!("Popout blank Ctrl+T, search, send, restore, close, return and focus OK");
                                            other.on_next_frame(move|other,cx|key("ctrl-shift-tab",other,cx));
                                        }).unwrap();
                                        phase=78;
                                    }
                                    78=>{
                                        let handle=s.tabs[s.active].popout.unwrap();
                                        assert_eq!(s.window_tab(handle).unwrap().n.path,"LabTemplates/Проба.md");
                                        handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-w",other,cx))).unwrap();
                                        phase=79;
                                    }
                                    79=>{
                                        // Ctrl+W releases the selected child editor. Main-window
                                        // activation can change independently of that selection.
                                        let returned=s.tabs.iter().find(|t|t.n.path=="LabTemplates/Проба.md").unwrap();
                                        if returned.popout.is_some(){
                                            eprintln!("phase 79: waiting for Ctrl+W to return the editor");
                                            return false;
                                        }
                                        let t=s.tabs.iter().find(|t|t.n.path=="Window.md").unwrap();
                                        let handle=t.popout.unwrap();
                                        assert_eq!(s.window_tab(handle).unwrap().n.path,"Window.md");
                                        #[cfg(windows)]
                                        {
                                            // The system chooses the topmost window at mouse-up. A restored
                                            // popout may cover the old hard-coded drop point.
                                            use raw_window_handle::{HasWindowHandle,RawWindowHandle};
                                            use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::WindowFromPoint};
                                            let RawWindowHandle::Win32(main)=HasWindowHandle::window_handle(&*w).unwrap().as_raw() else{unreachable!()};
                                            let bounds=w.bounds();
                                            let physical=|v:gpui::Pixels|(f32::from(v)*w.scale_factor()).round() as i32;
                                            let Some(target)=[(0.06,0.2),(0.94,0.2),(0.06,0.9),(0.94,0.9),(0.5,0.08),(0.5,0.95)]
                                                .into_iter().map(|(x,y)|bounds.origin+gpui::point(bounds.size.width*x,bounds.size.height*y))
                                                .find(|p|{
                                                    let point=POINT{x:physical(p.x),y:physical(p.y)};
                                                    // SAFETY: compare only, no dereference or input sent to other processes.
                                                    (unsafe{WindowFromPoint(point)}) as isize==main.hwnd.get()
                                                }) else{
                                                    eprintln!("phase 79: drop area obscured, restoring test windows");
                                                    w.activate_window();
                                                    handle.update(cx,|_,child,_|child.on_next_frame(|child,_|child.activate_window())).unwrap();
                                                    return false;
                                                };
                                            handle.update(cx,|_,child,_|child.on_next_frame(move|child,cx|{
                                                use gpui::{MouseButton,MouseDownEvent,MouseMoveEvent,MouseUpEvent,PlatformInput,point,px};
                                                let start=point(px(32.),px(25.));
                                                let end=target-child.bounds().origin;
                                                let left=MouseButton::Left;
                                                child.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:start,pressed_button:None,modifiers:Default::default()}),cx);
                                                child.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button:left,position:start,click_count:1,modifiers:Default::default(),first_mouse:false}),cx);
                                                for position in [start+point(px(12.),px(0.)),end]{
                                                    child.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:Some(left),modifiers:Default::default()}),cx);
                                                }
                                                assert!(cx.has_active_drag());
                                                child.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button:left,position:end,click_count:1,modifiers:Default::default()}),cx);
                                            })).unwrap();
                                            phase=83;
                                        }
                                        #[cfg(not(windows))]
                                        {
                                            handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-shift-w",other,cx))).unwrap();
                                            phase=83;
                                        }
                                    }
                                    83 if s.tabs.iter().any(|t|t.n.path=="Window.md"&&t.popout.is_some())=>return false,
                                    83=>{
                                        assert_eq!(s.tabs[s.active].n.path,"Window.md");
                                        assert!(s.tabs[s.active].popout.is_none());
                                        s.action(Cmd::Popout,w,cx);
                                        s.open("LabTemplates/Проба.md".into(),w,cx);
                                        phase=84;
                                    }
                                    84 if s.tabs.iter().any(|t|t.n.path=="Window.md"&&t.popout.is_some())=>{
                                        s.action(Cmd::Popout,w,cx);
                                        phase=81;
                                    }
                                    81 if s.tabs[s.active].popout.is_some()=>{
                                        let first=s.tabs[s.active].popout.unwrap();
                                        let handle=s.tabs.iter().find(|t|t.n.path=="Window.md").unwrap().popout.unwrap();
                                        assert_ne!(handle.window_id(),first.window_id());
                                        let drag=super::tabs::DragTab::detached(&s.tabs[s.active]);
                                        let outside=gpui::point(gpui::px(-1e6),gpui::px(-1e6));s.transfer_tab(&drag,first,handle,outside,w,cx);
                                        assert!(s.window_tab(first).is_none());
                                        s.transfer_tab(&drag,first,w.window_handle(),outside,w,cx);
                                        assert!(s.tabs[s.active].popout.is_some());
                                        s.transfer_tab(&drag,handle,w.window_handle(),outside,w,cx);
                                        assert!(!s.preview());
                                        let row=s.window_rows[&handle.window_id()].scroll.bounds();
                                        let target=handle.update(cx,|_,child,_|child.bounds().origin).unwrap()+gpui::point(row.left()+gpui::px(4.),row.center().y);
                                        s.transfer_tab(&drag,w.window_handle(),handle,target,w,cx);
                                        assert_eq!(s.window_tabs(handle)[0].e.entity_id(),drag.editor);
                                        assert_eq!(s.window_tab(handle).unwrap().n.path,"LabTemplates/Проба.md");
                                        handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-9",other,cx))).unwrap();
                                        phase=82;
                                    }
                                    82=>{
                                        let handle=s.tabs[s.active].popout.unwrap();
                                        let t=s.window_tab(handle).unwrap();
                                        assert_eq!(t.n.path,"Window.md");
                                        let path=lab.path().join("Window.md");
                                        let editor=t.e.clone();
                                        handle.update(cx,|_,other,_|{
                                            other.on_next_frame(move|other,cx|{
                                                editor.update(cx,|e,cx|e.insert("локально ",other,cx));
                                                fs::write(path,"external").unwrap();
                                                key("ctrl-w",other,cx);
                                            });
                                        }).unwrap();
                                        phase=75;
                                    }
                                    75=>{
 if !copy_started {
                                        let t=s.tabs.iter().find(|t|t.n.path=="Window.md").unwrap();
                                        assert!(t.popout.is_some() && t.conflict.is_some());
                                        let handle=t.popout.unwrap();
                                        let editor=t.e.entity_id();
                                        assert_eq!(fs::read_to_string(lab.path().join("Window.md")).unwrap(),"external");
                                        s.open("Window.md".into(),w,cx);
                                        s.action(Cmd::KeepBoth,w,cx);
 copy_window=Some((handle,editor));
 copy_started=true;
 return false;
 }
 copy_started=false;
 let (handle,editor)=copy_window.take().unwrap();
                                        assert!(s.tabs[s.active].n.text.contains("локально"));
                                        assert_eq!(s.window_tab(handle).unwrap().e.entity_id(),editor);
                                        handle.update(cx,|_,other,_|other.on_next_frame(move|other,cx|key("ctrl-w",other,cx))).unwrap();
                                        assert_eq!(fs::read_to_string(lab.path().join("Window.md")).unwrap(),"external");
                                        s.open("LabTemplates/Проба.md".into(),w,cx);
                                        // Let the final focus and accessibility updates reach Windows
                                        // before destroying the window backing their UIA provider.
                                        w.blur(cx);
                                        phase=36;
                                    }
                                    36=>{
                                        assert!(s.picker.is_none());
                                        let note=&s.tabs[s.active].n;
                                        assert_eq!(note.path,"LabTemplates/Проба.md");
                                        assert_eq!(fs::read_to_string(lab.path().join(&note.path)).unwrap(),note.text);
                                        #[cfg(windows)] fs::write(lab.path().join("Перенос между группами.md"),"Проверка").unwrap();
                                        for i in 0..16 {
                                            fs::write(lab.path().join(format!("Длинная вкладка {i:02}.md")),if i==15{LIVE.to_string()}else{format!("Текст {i}")}).unwrap();
                                        }
                                        s.v=vault::Vault::open(lab.path()).unwrap().into();
                                        s.stacked=false;
                                        for i in 0..16 {
                                            s.open(format!("Длинная вкладка {i:02}.md"),w,cx);
                                        }
                                        assert_eq!(s.active,s.tabs.len()-1);
                                        if s.preview() {s.action(Cmd::Read,w,cx);}
                                        assert!(!s.preview());
                                        cx.notify();
                                        phase=85;
                                    }
                                    85=>{
                                        #[cfg(windows)] if !drop_check.advance(s,w,cx,waiting){return false}
                                        let row=&s.strips[0].scroll;
                                        let tab=row.bounds_for_item(s.active).unwrap();
                                        assert!(row.offset().x<gpui::px(-500.));
                                        assert!(tab.right()+row.offset().x<=row.bounds().right()+gpui::px(1.));
                                        w.on_next_frame(move|w,cx|key("ctrl-1",w,cx));
                                        phase=86;
                                    }
                                    86=>{
                                        assert_eq!(s.active,0);
                                        let row=&s.strips[0].scroll;
                                        assert!(row.offset().x.abs()<gpui::px(1.));
                                        let bounds=row.bounds();
                                        let start=row.bounds_for_item(0).unwrap().center();
                                        w.on_next_frame(move|w,cx|{
                                            use gpui::{MouseButton,MouseDownEvent,MouseMoveEvent,PlatformInput,point,px};
                                            let left=MouseButton::Left;
                                            let end=point(bounds.right()-px(3.),bounds.center().y);
                                            w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:start,pressed_button:None,modifiers:Default::default()}),cx);
                                            w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button:left,position:start,click_count:1,modifiers:Default::default(),first_mouse:false}),cx);
                                            for position in [start+point(px(12.),px(0.)),end]{
                                                w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:Some(left),modifiers:Default::default()}),cx);
                                            }
                                            assert!(cx.has_active_drag());
                                        });
                                        phase=87;
                                    }
                                    87=>{
                                        let row=&s.strips[0].scroll;
                                        let bounds=row.bounds();
                                        let edge=gpui::point(bounds.right()-gpui::px(3.),bounds.center().y);
                                        let pointer=w.mouse_position();
                                        assert!(cx.has_active_drag() && super::tabs::dragging(w,cx),"lost tab drag at {:?}",row.offset());
                                        if row.offset().x>=gpui::px(-40.) && waiting<10 {
                                            eprintln!("Tab drag {waiting}: {:?} pointer {pointer:?} edge {edge:?}",row.offset());
                                            if pointer!=edge {
                                                w.on_next_frame(move|w,cx|{
                                                    w.dispatch_event(gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent{position:edge,pressed_button:Some(gpui::MouseButton::Left),modifiers:Default::default()}),cx);
                                                });
                                            }
                                            return false;
                                        }
                                        assert!(row.offset().x<gpui::px(-40.),"edge drag {:?} pointer {pointer:?} edge {edge:?}",row.offset());
                                        assert!(cx.stop_active_drag(w));
                                        w.on_next_frame(move|w,cx|{
                                            w.dispatch_event(gpui::PlatformInput::MouseUp(gpui::MouseUpEvent{button:gpui::MouseButton::Left,position:w.mouse_position(),click_count:1,modifiers:Default::default()}),cx);
                                            key("ctrl-9",w,cx);
                                        });
                                        phase=88;
                                    }
                                    88=>{
                                        assert_eq!(s.tabs[s.active].n.path,"Длинная вкладка 15.md");
                                        let row=&s.strips[0].scroll;
                                        let tab=row.bounds_for_item(s.active).unwrap();
                                        assert!(tab.right()+row.offset().x<=row.bounds().right()+gpui::px(1.));
                                        if s.preview(){ s.action(Cmd::Read,w,cx); }
                                        assert!(s.workspace.live);
                                        phase=114;
                                    }
                                    114=>{
                                        let editor=s.tabs[s.active].e.read(cx);
                                        let normal=editor.row_bounds(0).unwrap().size.height;
                                        assert_eq!(editor.row_bounds(2).unwrap().size.height,normal,"compact address");
                                        let at=LIVE.find("раз]]").unwrap();
                                        s.tabs[s.active].e.update(cx,|e,cx|e.set_selected_range(at..at,cx));
                                        phase=115;
                                    }
                                    115=>{
                                        let editor=s.tabs[s.active].e.read(cx);
                                        let normal=editor.row_bounds(0).unwrap().size.height;
                                        assert!(editor.row_bounds(2).unwrap().size.height>normal,"source must wrap");
                                        s.tabs[s.active].e.update(cx,|e,cx|e.set_selected_range(0..0,cx));
                                        phase=116;
                                    }
                                    116=>{
                                        let editor=s.tabs[s.active].e.clone();
                                        assert_eq!(editor.read(cx).value().as_ref(),LIVE);
                                        assert!(s.sync(w,cx));
                                        editor.update(cx,|e,cx|{
                                            e.focus(w,cx);
                                            let start="🌱 ".encode_utf16().count();
                                            e.replace_and_mark_text_in_range(Some(start..start),"に",Some(1..1),w,cx);
                                            e.replace_and_mark_text_in_range(None,"にほん",Some(3..3),w,cx);
                                        });
                                        assert!(editor.read(cx).is_composing());
                                        assert_eq!(editor.read(cx).value().as_ref(),LIVE.replace("Проверка","にほんПроверка"));
                                        assert!(!s.sync(w,cx));
                                        phase=117;
                                    }
                                    117=>{
                                        let editor=s.tabs[s.active].e.clone();
                                        assert!(editor.read(cx).is_composing());
                                        assert!(!s.sync(w,cx));
                                        assert!(s.tabs[s.active].draft.is_none());
                                        assert_eq!(fs::read_to_string(lab.path().join("Длинная вкладка 15.md")).unwrap(),LIVE);
                                        assert!(s.format_note(editor.entity_id(),&Cmd::Lines(vault::LineStyle::Task),w,cx).is_err());
                                        let e=editor.read(cx);
                                        assert!(e.row_bounds(2).unwrap().size.height>e.row_bounds(0).unwrap().size.height);
                                        editor.update(cx,|e,cx|e.replace_text_in_range(None,"日本",w,cx));
                                        assert!(!editor.read(cx).is_composing());
                                        assert!(s.sync(w,cx));
                                        assert_eq!(fs::read_to_string(lab.path().join("Длинная вкладка 15.md")).unwrap(),LIVE.replace("Проверка","日本Проверка"));
                                        phase=118;
                                    }
                                    118=>{
                                        let e=s.tabs[s.active].e.read(cx);
                                        assert_eq!(e.row_bounds(2).unwrap().size.height,e.row_bounds(0).unwrap().size.height);
                                        w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
                                        phase=119;
                                    }
                                    119=>{
                                        let editor=s.tabs[s.active].e.clone();
                                        assert_eq!(editor.read(cx).value().as_ref(),LIVE);
                                        assert!(s.sync(w,cx));
                                        editor.update(cx,|e,cx|{
                                            e.set_selected_range(0..0,cx);
                                            e.replace_and_mark_text_in_range(None,"中",None,w,cx);
                                            e.replace_and_mark_text_in_range(None,"",None,w,cx);
                                        });
                                        assert!(!editor.read(cx).is_composing());
                                        assert!(s.sync(w,cx));
                                        assert_eq!(fs::read_to_string(lab.path().join("Длинная вкладка 15.md")).unwrap(),LIVE);
                                        phase=109;
                                    }
                                    109|111=>{
                                        let editor=s.tabs[s.active].e.read(cx);
                                        assert_eq!(editor.value().as_ref(),LIVE);
                                        assert_eq!(editor.row_bounds(2).unwrap().size.height,editor.row_bounds(0).unwrap().size.height,"recompact");
                                        let link=phase==111;
                                        let token=if link{"назад"}else{"[ ]"};
                                        if !link {
                                            let bullet=LIVE.find("- [ ]").unwrap();
                                            let bounds=editor.range_to_bounds(&(bullet..bullet+2)).unwrap();
                                            assert!(bounds.size.width.abs()<gpui::px(1.),"bullet still visible {bounds:?}");
                                        }
                                        let start=LIVE.find(token).unwrap();
                                        if link {
                                            let first=LIVE.find("[[").unwrap();
                                            let label=LIVE.find("раз]]").unwrap();
                                            let left=editor.range_to_bounds(&(first..label)).unwrap();
                                            assert!(left.size.width.abs()<gpui::px(1.),"hidden address still takes space {left:?}");
                                        }
                                        let point=editor.range_to_bounds(&(start..start+token.len())).unwrap().center();
                                        w.on_next_frame(move|w,cx|live_click(point,link,w,cx));
                                        phase+=1;
                                    }
                                    110=>{
                                        assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(),LIVE.replace("[ ]","[x]"));
                                        w.on_next_frame(move|w,cx|key("ctrl-z",w,cx));
                                        phase=111;
                                    }
                                    112=>{
                                        assert_eq!(s.tabs[s.active].n.path,"Длинная вкладка 14.md","{}",s.status);
                                        assert!(s.sync(w,cx));
                                        assert_eq!(fs::read_to_string(lab.path().join("Длинная вкладка 15.md")).unwrap(),LIVE);
                                        let editor=s.tabs[s.active].e.clone();
                                        editor.update(cx,|e,cx|{
                                            e.focus(w,cx);
                                            e.set_selected_range(0..0,cx);
                                            e.replace_and_mark_text_in_range(None,"てすと",None,w,cx);
                                        });
                                        fs::write(lab.path().join("Длинная вкладка 14.md"),"Внешняя версия").unwrap();
                                        assert!(!s.sync(w,cx));
                                        phase=120;
                                    }
                                    120=>{
 if !copy_started {
                                        let editor=s.tabs[s.active].e.clone();
                                        let path=s.tabs[s.active].n.path.clone();
                                        assert!(editor.read(cx).is_composing());
                                        assert_eq!(editor.read(cx).value().as_ref(),"てすとТекст 14");
                                        assert!(s.tabs[s.active].draft.is_none());
                                        editor.update(cx,|e,cx|e.replace_text_in_range(None,"テスト",w,cx));
                                        assert!(!s.sync(w,cx));
                                        assert!(s.tabs[s.active].conflict.is_some());
                                        let draft=s.v.drafts().unwrap().into_iter().find(|d| d.path==path).unwrap();
                                        assert_eq!(s.v.snapshot_text(&path,&draft).unwrap(),"テストТекст 14");
                                        s.action(Cmd::KeepBoth,w,cx);
 copy_started=true;
 return false;
 }
 copy_started=false;
 let path=String::from("Длинная вкладка 14.md");
                                        assert_ne!(s.tabs[s.active].n.path,path);
                                        assert_eq!(fs::read_to_string(lab.path().join(&s.tabs[s.active].n.path)).unwrap(),"テストТекст 14");
                                        assert_eq!(fs::read_to_string(lab.path().join(&path)).unwrap(),"Внешняя версия");
                                        assert!(s.v.drafts().unwrap().iter().all(|d| d.path!=path));
                                        assert!(s.v.tree(&Default::default(),0).contains(&"Доска.canvas".into()));
                                        s.action(Cmd::Open("Доска.canvas".into()),w,cx);
                                        assert!(s.board.is_some(),"{}",s.status);
                                        phase=121;
                                    }
                                    121=>{
                                        let view=s.board.as_mut().unwrap();
                                        assert_eq!(view.data.edges.len(),1);
                                        assert_eq!(view.previews["b"].text,"Связь");
                                        assert!(view.previews["a"].text.contains("Маяк СЕВЕР"));
                                        assert!(view.bounds.get().top()>gpui::px(0.));
                                        assert!(view.bounds.get().size.height<w.viewport_size().height);
                                        let a=view.screen(&view.data.nodes[0]);
                                        let b=view.screen(&view.data.nodes[1]);
                                        assert!(a.right()<b.left());
                                        view.magnify(1.2,Default::default());
                                        assert!(view.screen(&view.data.nodes[0]).size.width>a.size.width);
                                        s.key(&gpui::KeyDownEvent{keystroke:Keystroke::parse("shift-1").unwrap(),is_held:false,prefer_character_input:false},w,cx);
                                        let view=s.board.as_mut().unwrap();
                                        assert_eq!(view.screen(&view.data.nodes[0]),a);
                                        view.magnify(1.2,Default::default());
                                        cx.notify();
                                        phase=122;
                                    }
                                    122=>{
                                        let view=s.board.as_ref().unwrap();
                                        let pos=view.bounds.get().origin+view.screen(&view.data.nodes[0]).center();
                                        w.on_next_frame(move|w,cx| {
                                            live_click(pos,false,w,cx);
                                            w.on_next_frame(move|w,cx| counted_click(pos,gpui::MouseButton::Left,Default::default(),2,w,cx));
                                        });
                                        cx.notify();
                                        phase=123;
                                    }
                                    123=>{
                                        assert!(s.board.is_none());
                                        assert_eq!(s.tabs[s.active].n.path,"Проекты/А.md","{}",s.status);
                                        assert_eq!(s.boards.len(),1);
                                        assert!(!s.boards[0].active);
                                        assert_eq!(s.boards[0].zoom,1.2);
                                        s.action(Cmd::Link("Обзор.md".into(),"Доска.canvas|Схема".into()),w,cx);
                                        assert!(s.board.is_some());
                                        assert_eq!(s.board_states()[0].zoom,1.2);
                                        s.action(Cmd::Delete,w,cx);
                                        assert!(s.deleting.is_none());
                                        fs::write(lab.path().join("Вторая.canvas"),"{}").unwrap();
                                        s.v=vault::Vault::open(lab.path()).unwrap().into();
                                        s.action(Cmd::Open("Вторая.canvas".into()),w,cx);
                                        s.board.as_mut().unwrap().magnify(2.,gpui::point(gpui::px(25.),gpui::px(30.)));
                                        assert_eq!(s.board_states()[1].pan,[-25.,-30.]);
                                        s.action(Cmd::Cycle(false),w,cx);
                                        assert_eq!(s.board.as_ref().unwrap().path,"Доска.canvas");
                                        s.action(Cmd::TabNumber(9),w,cx);
                                        assert_eq!(s.board.as_ref().unwrap().path,"Вторая.canvas");
                                        assert!(s.save_session(w,cx),"{:?}",s.layout_error);
                                        let stored=s.v.layouts().unwrap().last.unwrap();
                                        assert_eq!(stored.boards,s.board_states());
                                        s.action(Cmd::Close,w,cx);
                                        assert_eq!(s.boards.len(),1);
                                        s.apply_layout(stored.clone(),w,cx);
                                        assert_eq!(s.board_states(),stored.boards);
                                        assert_eq!(s.board.as_ref().unwrap().path,"Вторая.canvas");
                                        phase=124;
                                    }
                                    124=>{
                                        w.on_next_frame(move|w,cx|key("ctrl-tab",w,cx));
                                        phase=128;
                                    }
                                    128=>{
                                        assert!(s.board.is_none());
                                        w.on_next_frame(move|w,cx|key("ctrl-shift-tab",w,cx));
                                        phase=129;
                                    }
                                    129=>{
                                        assert_eq!(s.board.as_ref().unwrap().path,"Вторая.canvas");
                                        assert_eq!(s.board_states()[1].pan,[-25.,-30.]);
                                        s.action(Cmd::Close,w,cx);
                                        s.action(Cmd::TabNumber(9),w,cx);
                                        assert_eq!(s.board.as_ref().unwrap().path,"Доска.canvas");
                                        s.change_setting(super::settings::Setting::Canvas,w,cx).unwrap();
                                        assert!(s.board.is_none());
                                        assert!(!s.v.workspace().unwrap().canvas);
                                        s.action(Cmd::Open("Доска.canvas".into()),w,cx);
                                        assert!(s.board.is_none());
                                        s.change_setting(super::settings::Setting::Canvas,w,cx).unwrap();
                                        assert!(s.v.workspace().unwrap().canvas);
                                        s.action(Cmd::Open("Доска.canvas".into()),w,cx);
                                        assert!(s.board.is_some());
                                        s.close_board(w,cx);
                                        assert!(s.boards.is_empty());
                                        s.action(Cmd::Quick,w,cx);
                                        s.picker.as_ref().unwrap().input.update(cx,|i,cx|i.set_value("доска",w,cx));
                                        phase=125;
                                    }
                                    125 if s.picker.as_ref().unwrap().rows.len()==1=>{
                                        let rows=&s.picker.as_ref().unwrap().rows;
                                        assert_eq!(rows.len(),1);
                                        assert!(matches!(&rows[0].1,Cmd::Open(path) if path=="Доска.canvas"));
                                        w.on_next_frame(move|w,cx|key("enter",w,cx));
                                        phase=126;
                                    }
                                    126=>{
                                        assert_eq!(s.board.as_ref().unwrap().path,"Доска.canvas");
                                        w.on_next_frame(move|w,cx|key("ctrl-w",w,cx));
                                        phase=127;
                                    }


                                    _ => (),
                                }
                                return false;
                            }
                            if !s.paths.iter().any(|p| p == "Moved.md") {
                                return false;
                            }
                            if s.paths.iter().any(|p| p == "A.md") {
                                return false;
                            }
 if !copy_started {
                            s.tabs[s.active]
                                .e
                                .update(cx, |e, cx| e.insert("LOCAL", w, cx));
                            assert!(!s.sync(w, cx));
                            s.action(Cmd::KeepBoth, w, cx);
 copy_started=true;
 return false;
 }
 copy_started=false;
                            assert!(s.tabs[s.active].n.text.contains("LOCAL"));
                            assert!(!file.exists());
                            assert_eq!(
                                fs::read_to_string(dir.join("Moved.md")).unwrap(),
                                "RELOAD"
                            );
                            s.tabs.clear();
                            s.back.clear();
                            s.ahead.clear();
                            s.v = vault::Vault::open(lab.path()).unwrap().into();
                            s.layouts = s.v.layouts().unwrap();
                            s.open("Обзор.md".into(), w, cx);
                            s.action(Cmd::Read, w, cx);
                            s.action(Cmd::Search, w, cx);
                            s.q.update(cx, |q, cx| q.set_value("маяк", w, cx));
                            s.action(Cmd::Tags,w,cx);
                            phase = 32;
                            false
                        })).unwrap()
                        .unwrap();
                    if done {
                        return;
                    }
                    editor_window.update(cx, |_,w,cx|{
                        let schedule=|w:&mut Window|{
                            let frame=frames.clone();
                            w.on_next_frame(move|w,_|w.on_next_frame(move|w,_|w.on_next_frame(move|_,_|drop(frame))));
                        };
                        schedule(w);
                        for child in cx.windows() {
                            if child.window_id()!=editor_window.window_id() {
                                let _=child.update(cx,|_,other,_|schedule(other));
                            }
                        }
                    }).unwrap();
                }
                eprintln!("Native test timed out in phase {phase}, card step {card_step}");
                let _ = editor_window.update(cx, |_, w, _| w.remove_window());
            })
            .detach();
        });
        });
    })
}
