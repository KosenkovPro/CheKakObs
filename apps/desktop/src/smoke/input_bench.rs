//! Synthetic editor input through GPUI. Only writes to a private fixture copy.
use super::{
    App, Desk, Entity, EntityInputHandler, Focusable, Ordering, PASSED, Window, tree_bench,
};
use std::{
    cell::RefCell,
    fs,
    sync::OnceLock,
    time::{Duration, Instant},
};

const TOKENS: [&str; 4] = ["я", "A", "🧭", "е\u{301}"];
const SHORT: usize = 20;
const CONTINUOUS: usize = 160;
struct Fixture {
    name: String,
    original: String,
    after_load: bool,
    steps: usize,
    started: Instant,
}
static FIXTURE: OnceLock<Fixture> = OnceLock::new();
struct Signal {
    start: Instant,
    prefix: String,
    matched: usize,
    paint: Option<Duration>,
}
thread_local! {static SIGNAL:RefCell<Option<Signal>>=const{RefCell::new(None)};}

pub(in crate::smoke) fn run_fixture(name: &str) {
    let continuous = name == "continuous-5M";
    let name = if continuous { "loaded-5M" } else { name };
    let after_load = name.starts_with("loaded-");
    let name = name.strip_prefix("loaded-").unwrap_or(name);
    assert!(matches!(
        name,
        "10K" | "1M" | "5M" | "line" | "links" | "mixed" | "table"
    ));
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/generated/docs")
        .join(format!("{name}.md"));
    let original = fs::read_to_string(&file).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("Input.md");
    fs::write(&copy, &original).unwrap();
    println!("input_start,{name},{}", original.len());
    assert!(
        FIXTURE
            .set(Fixture {
                name: name.to_string(),
                after_load,
                steps: if continuous { CONTINUOUS } else { SHORT },
                original,
                started: Instant::now()
            })
            .is_ok()
    );
    super::run(Some(dir.path().into()));
    let data = &FIXTURE.get().unwrap().original;
    assert!(fs::read(&copy).unwrap() == data.as_bytes());
    assert!(fs::read(&file).unwrap() == data.as_bytes());
    println!("input_restored,{name}");
}

pub(crate) fn shaped(start: usize, line: &str) {
    SIGNAL.with_borrow_mut(|s| {
        if let Some(s) = s {
            // After a soft break the next run starts at its UTF-8 byte offset.
            if start == 0 {
                s.matched = 0
            }
            if start == s.matched && start < s.prefix.len() {
                let n = line.len().min(s.prefix.len() - start);
                if line.as_bytes()[..n] == s.prefix.as_bytes()[start..start + n] {
                    s.matched += n
                }
            }
        }
    })
}
// The spacer provider is called immediately after the editor paints a buffer row.
pub(crate) fn painted() {
    SIGNAL.with_borrow_mut(|s| {
        if let Some(s) = s
            && s.matched == s.prefix.len()
            && s.paint.is_none()
        {
            s.paint = Some(s.start.elapsed());
        }
    });
}

pub(crate) fn poll(sync: bool, start: Instant, io: Instant) {
    if let Some(fixture) = FIXTURE.get() {
        let end = Instant::now();
        println!(
            "input_poll,{},{},{},{},{}",
            fixture.name,
            sync,
            start.duration_since(fixture.started).as_micros(),
            io.duration_since(start).as_micros(),
            end.duration_since(io).as_micros()
        );
    }
}

pub(super) fn start(desk: &Entity<Desk>, w: &Window) -> bool {
    let Some(fixture) = FIXTURE.get() else {
        return false;
    };
    let probe = Probe {
        desk: desk.clone(),
        fixture,
        step: 0,
        saw_draft: false,
        saw_save: false,
        prefix: String::new(),
        apply: Duration::ZERO,
        last_input: Instant::now(),
        ready_since: None,
    };
    w.on_next_frame(move |w, cx| probe.frame(w, cx));
    true
}
struct Probe {
    desk: Entity<Desk>,
    fixture: &'static Fixture,
    step: usize,
    saw_draft: bool,
    saw_save: bool,
    prefix: String,
    apply: Duration,
    last_input: Instant,
    ready_since: Option<Instant>,
}
impl Probe {
    fn frame(mut self, w: &mut Window, cx: &mut App) {
        let now = Instant::now();
        let state = self.desk.read(cx);
        let ed = state.tabs[state.active].e.clone();
        let name = &self.fixture.name;
        if self.step == 0 {
            assert!(state.workspace.live && state.workspace.words && !state.preview());
            let tab = &state.tabs[state.active];
            let loaded = tab.live.current_for_test(ed.read(cx))
                && tab.counts.as_ref().is_some_and(|c| c.result.is_some());
            if !loaded {
                self.ready_since = None
            }
            let waiting = self.fixture.after_load
                && (!loaded
                    || self.ready_since.get_or_insert(now).elapsed() < Duration::from_millis(500));
            if waiting
                || ed.read(cx).row_bounds(0).is_none()
                || !ed.read(cx).focus_handle(cx).is_focused(w)
            {
                assert!(
                    self.fixture.started.elapsed() < Duration::from_secs(90),
                    "editor startup {name}"
                );
                w.on_next_frame(move |w, cx| self.frame(w, cx));
                return;
            }
            assert_eq!(ed.read(cx).selected_range(), 0..0);
            println!("input_after_load,{}", self.fixture.after_load);
            println!(
                "input_ready,{name},{},{:?},{}",
                self.fixture.started.elapsed().as_micros(),
                w.viewport_size(),
                w.scale_factor()
            );
        } else if self.step <= self.fixture.steps {
            let signal = SIGNAL.with_borrow_mut(|s| {
                if s.as_ref().unwrap().paint.is_some() {
                    s.take()
                } else {
                    None
                }
            });
            let Some(signal) = signal else {
                assert!(
                    SIGNAL.with_borrow(
                        |s| s.as_ref().unwrap().start.elapsed() < Duration::from_secs(45)
                    ),
                    "no changed row painted for {name} step {}",
                    self.step
                );
                w.on_next_frame(move |w, cx| self.frame(w, cx));
                return;
            };
            let next = now.duration_since(signal.start);
            let paint = signal.paint.unwrap();
            assert!(paint >= self.apply && next >= paint);
            let editor = ed.read(cx);
            if self.fixture.steps == CONTINUOUS {
                let t = &state.tabs[state.active];
                assert!(t.conflict.is_none());
                self.saw_draft |= t.draft.is_some();
                if t.n.text.len() > self.fixture.original.len() && !self.saw_save {
                    let added = t.n.text.len() - self.fixture.original.len();
                    assert!(self.prefix.starts_with(&t.n.text[..added]));
                    assert!(t.n.text[added..] == self.fixture.original);
                    self.saw_save = true;
                    println!("input_periodic_save,{name},{},{}", self.step, added);
                }
            }
            let n = self.prefix.len();
            assert_eq!(editor.selected_range(), n..n);
            assert_eq!(editor.text().len(), self.fixture.original.len() + n);
            let mem = tree_bench::memory();
            println!(
                "input_sample,{name},{},{},{},{},{},{},{}",
                self.step,
                self.apply.as_micros(),
                paint.as_micros(),
                next.as_micros(),
                mem.WorkingSetSize,
                mem.PrivateUsage,
                mem.PeakWorkingSetSize
            );
        }
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        if self.step >= self.fixture.steps {
            if self.fixture.steps == CONTINUOUS {
                assert!(
                    self.saw_draft && self.saw_save,
                    "expected both draft and periodic save during continuous typing"
                );
            }
            let tab = &state.tabs[state.active];
            let counts = tab.counts.as_ref().and_then(|c| c.result);
            let current = tab.live.current_for_test(ed.read(cx));
            if !current || counts.is_none() {
                assert!(
                    self.last_input.elapsed() < Duration::from_secs(60),
                    "pending after input {name}, current {current}, counts {counts:?}"
                );
                self.step = self.fixture.steps + 1;
                w.on_next_frame(move |w, cx| self.frame(w, cx));
                return;
            }
            let mem = tree_bench::memory();
            println!(
                "input_settled,{name},{},{},{}",
                self.last_input.elapsed().as_micros(),
                mem.WorkingSetSize,
                mem.PeakWorkingSetSize
            );
            let expected = format!("{}{}", self.prefix, self.fixture.original);
            assert_eq!(counts, Some(vault::Counts::note(&expected)));
            assert!(ed.read(cx).value().as_ref() == expected);
            if self.fixture.after_load && name == "5M" {
                self.verify_autosave(w, cx);
                return;
            }
            assert!(self.desk.update(cx, |s, cx| s.sync(w, cx)));
            let saved = self.desk.read(cx).v.read("Input.md").unwrap();
            assert!(saved.text == expected);
            self.restore(w, cx);
            return;
        }
        let token = TOKENS[self.step % TOKENS.len()];
        self.step += 1;
        self.prefix.push_str(token);
        let prefix = self.prefix.clone();
        let start = Instant::now();
        self.last_input = start;
        SIGNAL.set(Some(Signal {
            start,
            prefix,
            matched: 0,
            paint: None,
        }));
        ed.update(cx, |e, cx| e.replace_text_in_range(None, token, w, cx));
        self.apply = start.elapsed();
        w.on_next_frame(move |w, cx| self.frame(w, cx));
    }

    fn verify_autosave(mut self, w: &mut Window, cx: &mut App) {
        let s = self.desk.read(cx);
        let t = &s.tabs[s.active];
        assert!(t.conflict.is_none());
        if t.n.text.len() != self.fixture.original.len() + self.prefix.len() || t.draft.is_some() {
            assert!(
                self.last_input.elapsed() < Duration::from_secs(10),
                "automatic save timeout"
            );
            w.on_next_frame(move |w, cx| self.verify_autosave(w, cx));
            return;
        }
        let latency = self.last_input.elapsed();
        let saved = s.v.read("Input.md").unwrap();
        assert_eq!(saved.rev, t.n.rev);
        assert!(
            saved.text == t.n.text
                && saved.text.strip_prefix(&self.prefix) == Some(self.fixture.original.as_str())
        );
        println!(
            "input_autosaved,{},{}",
            self.fixture.name,
            latency.as_micros()
        );
        let editor = t.e.clone();
        editor.update(cx, |e, cx| e.set_scroll_y_f64(-1e9, cx));
        self.last_input = Instant::now();
        w.on_next_frame(move |w, cx| self.tail(w, cx));
    }

    fn tail(self, w: &mut Window, cx: &mut App) {
        let s = self.desk.read(cx);
        let tab = &s.tabs[s.active];
        let ed = tab.e.read(cx);
        let len = ed.text().len();
        let n = self.prefix.len();
        assert_eq!(ed.selected_range(), n..n);
        if !tab.live.tail_for_test(len) || ed.scroll_y_f64() >= 0.0 {
            assert!(
                self.last_input.elapsed() < Duration::from_secs(10),
                "tail {:?}, offset {}",
                ed.visible_row_range(),
                ed.scroll_y_f64()
            );
            w.on_next_frame(move |w, cx| self.tail(w, cx));
            return;
        }
        println!("input_tail,{:?}", ed.visible_row_range());
        self.restore(w, cx);
    }
    fn restore(self, w: &mut Window, cx: &mut App) {
        let s = self.desk.read(cx);
        let ed = s.tabs[s.active].e.clone();
        let units = self.prefix.encode_utf16().count();
        ed.update(cx, |e, cx| {
            e.replace_text_in_range(Some(0..units), "", w, cx)
        });
        assert!(ed.read(cx).value().as_ref() == self.fixture.original);
        assert!(self.desk.update(cx, |s, cx| s.sync(w, cx)));
        if self.fixture.steps == CONTINUOUS {
            self.desk.update(cx, |s, cx| verify_races(s, w, cx));
            return;
        }
        PASSED.store(true, Ordering::SeqCst);
        w.remove_window();
    }
}

// Run after timing and restoration, in the same private synthetic vault.
// No callback can apply a worker's result inside the current Desk update.
fn verify_races(s: &mut Desk, w: &mut Window, cx: &mut gpui::Context<Desk>) {
    let body = "контроль ".repeat(34000) + "\n";
    assert!(body.len() > 512 * 1024);
    let initial = format!("\u{feff}{}", body.replace('\n', "\r\n"));
    for file in ["Left.md", "Right.md"] {
        std::sync::Arc::make_mut(&mut s.v)
            .create(file, &initial)
            .unwrap();
        s.open(file.into(), w, cx);
        let e = s.tabs[s.active].e.clone();
        e.update(cx, |ed, cx| {
            ed.replace_text_in_range(Some(0..0), file, w, cx)
        });
    }
    assert_eq!(s.tabs.len(), 3);
    let a = s.tabs[1].e.clone();
    let b = s.tabs[2].e.clone();
    // A scheduled completion checkpoints later edits once, without writing the
    // main file or recursively starting more work while typing continues.
    let before = s.tabs[1].n.rev.clone();
    assert!(s.periodic(false, w, cx));
    a.update(cx, |ed, cx| {
        ed.replace_text_in_range(Some(0..0), "late ", w, cx)
    });
    s.finish_scheduled(cx);
    assert!(
        s.pending_save
            .as_ref()
            .is_some_and(|job| job.contains(a.entity_id()))
    );
    a.update(cx, |ed, cx| ed.replace_text_in_range(Some(0..5), "", w, cx));
    s.finish_scheduled(cx);
    assert!(s.pending_save.is_none());
    assert_eq!(s.v.read("Left.md").unwrap().rev, before);
    let history = s.v.history("Left.md").unwrap();
    let draft = history.iter().find(|row| row.draft).unwrap();
    assert_eq!(
        s.v.snapshot_text("Left.md", draft).unwrap(),
        format!("late Left.md{body}")
    );
    let external = s.v.save("Right.md", &s.tabs[2].n.rev, "снаружи\n").unwrap();
    assert!(s.periodic(true, w, cx));
    assert!(s.pending_save.is_some());
    s.tabs.swap(1, 2);
    s.active = 1;
    b.update(cx, |ed, cx| {
        ed.replace_text_in_range(Some(0..0), "ещё ", w, cx)
    });
    a.update(cx, |ed, cx| {
        ed.replace_text_in_range(Some(0..0), "позже ", w, cx)
    });
    assert!(!s.sync(w, cx));
    assert!(s.pending_save.is_none());
    let disk = s.v.read("Left.md").unwrap();
    assert!(disk.text == format!("Left.md{body}"));
    assert_eq!(disk.format_label(), "UTF-8 BOM · CRLF");
    assert_eq!(s.tabs[2].n.rev, disk.rev);
    assert!(a.read(cx).value().as_ref() == format!("позже Left.md{body}"));
    assert!(s.tabs[2].draft.is_some() && s.tabs[2].conflict.is_none());
    assert!(s.tabs[1].draft.is_some() && s.tabs[1].conflict.is_some());
    assert_eq!(s.v.read("Right.md").unwrap().rev, external);
    for i in [1, 2] {
        let t = &s.tabs[i];
        let history = s.v.history(&t.n.path).unwrap();
        let draft = history.iter().find(|item| item.draft).unwrap();
        assert!(s.v.snapshot_text(&t.n.path, draft).unwrap() == t.e.read(cx).value().as_ref());
    }
    s.keep_both(w, cx);
    super::after_copy(cx.entity(), w, 0, move |desk, w, cx| {
        desk.update(cx, |s, cx| {
            let copy = &s.tabs[s.active].n.path;
            assert_ne!(copy, "Right.md");
            let local = s.v.read(copy).unwrap();
            assert!(local.text == format!("ещё Right.md{body}"));
            assert_eq!(local.format_label(), "UTF-8 BOM · CRLF");
            assert_eq!(s.v.read("Right.md").unwrap().rev, external);
            // Start another save, then undo the late prefix to the previous disk
            // version and immediately close. The closed tab must persist that undo.
            s.active = 2;
            assert!(s.periodic(true, w, cx));
            assert!(s.pending_save.is_some());
            a.update(cx, |ed, cx| ed.replace_text_in_range(Some(0..6), "", w, cx));
            assert!(a.read(cx).value().as_ref() == disk.text);
            s.action(crate::Cmd::Close, w, cx);
            assert!(s.pending_save.is_none());
            assert!(s.tabs.iter().all(|t| t.e != a));
            let after = s.v.read("Left.md").unwrap();
            assert_eq!(after.rev, disk.rev);
            assert!(after.text == disk.text);
            assert_eq!(s.v.read("Right.md").unwrap().rev, external);
            println!("input_races,late edit,external conflict,reorder,copy,close OK");
        });
        PASSED.store(true, Ordering::SeqCst);
        w.remove_window();
    });
}
