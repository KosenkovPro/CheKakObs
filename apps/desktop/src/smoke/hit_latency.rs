use super::{Desk, TREE_POINTS, Window, live_click, scripted_key};
use gpui::{Bounds, Context, EntityInputHandler, Pixels};
use std::{
    cell::RefCell,
    fs,
    path::Path,
    time::{Duration, Instant},
};

const START: &str = "Источник.md";
const TARGET: &str = "Цель.md";
const WORD: &str = "Долгота";
const START_BODY: &str = "Начало 🧭\n";
const EXTRA: usize = 4 * 6;
pub(super) const TICKS: usize = 56 + EXTRA + super::wrap_edit::TICKS;
struct Timing {
    begin: Instant,
    row: usize,
    offset: usize,
    queued: Option<Duration>,
    ready: Option<Duration>,
    applied: Option<Duration>,
    phases: [Option<Duration>; 3],
    paint: Option<Duration>,
}
thread_local! {static TIMING:RefCell<Option<Timing>>=const{RefCell::new(None)};}
pub(crate) fn stage(id: usize) {
    TIMING.with_borrow_mut(|state| {
        if let Some(t) = state {
            let now = Some(t.begin.elapsed());
            match id {
                0 => t.queued = now,
                1 => t.ready = now,
                2 => t.applied = now,
                3..=5 => {
                    if t.applied.is_some() && t.phases[id - 3].is_none() {
                        t.phases[id - 3] = now;
                    }
                }
                _ => unreachable!(),
            }
        }
    })
}
pub(crate) fn painted(line: usize, locate: &dyn Fn(usize) -> Option<Bounds<Pixels>>, w: &Window) {
    TIMING.with_borrow_mut(|state| {
        if let Some(t) = state
            && t.row == line
            && t.applied.is_some()
            && t.paint.is_none()
            && let Some(bounds) = locate(t.offset)
            && w.content_mask().bounds.contains(&bounds.center())
        {
            t.paint = Some(t.begin.elapsed());
        }
    })
}
fn paragraph(i: usize, mixed: bool) -> String {
    // An odd multiplier permutes all six base-eight choices before repeating.
    let mut value = i.wrapping_mul(114_109) ^ (i.wrapping_mul(114_109) << 7);
    let mut pick = |options: [&'static str; 8]| {
        let index = value & 7;
        value >>= 3;
        options[index]
    };
    let when = pick([
        "На рассвете",
        "Вчера",
        "После обеда",
        "Перед закатом",
        "Под вечер",
        "Утром",
        "В среду",
        "В начале недели",
    ]);
    let who = pick([
        "геологи",
        "мы",
        "ребята",
        "дежурные",
        "туристы",
        "картографы",
        "участники экспедиции",
        "наблюдатели",
    ]);
    let action = pick([
        "сверили",
        "обсудили",
        "уточнили",
        "проверили",
        "просмотрели",
        "записали",
        "сравнили",
        "изучили",
    ]);
    let what = pick([
        "координаты стоянки",
        "прогноз",
        "старые записи",
        "маршрут",
        "новые снимки",
        "показания приборов",
        "схему троп",
        "условия переправы",
    ]);
    let place = pick([
        "у озера",
        "на станции",
        "в лагере",
        "у переправы",
        "на склоне",
        "на берегу",
        "на перевале",
        "у ручья",
    ]);
    let end = pick([
        "выбрать место для ночлега",
        "продолжить путь",
        "позвать проводника",
        "дождаться лодки",
        "проверить снаряжение",
        "зайти в посёлок",
        "изменить маршрут",
        "уточнить время выезда",
    ]);
    let tool = if mixed { " в OpenStreetMap" } else { "" };
    format!("{when} {who} {action} {what}{tool} {place}. Затем решили {end}.\n")
}

fn fixture(variant: usize) -> String {
    if variant >= 7 {
        let mut text = String::new();
        const SIZE: usize = 8 * 1024 * 1024;
        for i in 0..1 << 18 {
            let line = paragraph(i, variant >= 9);
            if text.len() + line.len() > SIZE {
                text.extend(std::iter::repeat_n(' ', SIZE - text.len() - 1));
                text.push('\n');
                break;
            }
            text.push_str(&line);
            if text.len() == SIZE {
                break;
            }
        }
        assert_eq!(text.len(), SIZE);
        text.push_str(WORD);
        return text;
    }
    let rows = if variant == 0 { 8192 } else { 65536 };
    if variant >= 5 {
        let mut text = String::with_capacity(rows * 128 + WORD.len());
        for i in 0..rows {
            let topic = ["план", "архив", "проект", "заметки", "письма"][i % 5];
            let line =
                format!("Запись {i:05}. Сегодня обсуждали {topic} и следующую встречу на неделе.");
            assert!(line.len() <= 127);
            text.push_str(&line);
            text.extend(std::iter::repeat_n(' ', 127 - line.len()));
            text.push('\n');
        }
        text.push_str(WORD);
        return text;
    }
    let line = format!("{:x<127}\n", "sample ");
    assert_eq!(line.len(), 128);
    line.repeat(rows) + WORD
}
fn start(s: &mut Desk, dir: &Path, w: &mut Window, cx: &mut Context<Desk>) {
    s.enter_vault(vault::Vault::open(dir).unwrap(), w, cx);
    s.apply_layout(Default::default(), w, cx);
    s.workspace.search.collapsed = false;
    s.edit_note(START.into(), w, cx);
}
fn queue(s: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) {
    let r = s.v.find(WORD, 0, false, || false);
    assert_eq!(r.total, 1, "{}", s.status);
    let hit = r.groups[0].lines[0].clone();
    s.open_hit(TARGET.into(), hit, w, cx);
    assert!(s.pending_hit.is_some());
    assert_eq!(s.tabs[s.active].n.path, START);
}
#[derive(Default)]
pub(super) struct Check {
    tick: usize,
    edits: super::wrap_edit::Check,
    rows: usize,
    samples: Vec<LayoutSample>,
}
impl Check {
    pub fn step(
        &mut self,
        root: &Path,
        s: &mut Desk,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        if self.tick == TICKS {
            return true;
        }
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        if s.pending_hit.is_some() {
            return false;
        }
        let small = root.join("deferred-search");
        if self.tick >= 56 + EXTRA {
            if self.edits.step(self.tick - 56 - EXTRA, root, s, w, cx) {
                self.tick += 1;
                cx.notify();
            }
            return false;
        }
        if self.tick >= 49 + EXTRA {
            if !race(self.tick - EXTRA, s, &small, w, cx) {
                return false;
            }
            self.tick += 1;
            cx.notify();
            return false;
        }
        let rows = self.rows;
        let variant = self.tick.saturating_sub(7) / 6;
        let (wrap, live) = match variant {
            0 | 1 => (true, true),
            2 => (false, true),
            3 => (false, false),
            4 => (true, false),
            5 | 7 | 9 => (true, true),
            6 | 8 | 10 => (false, true),
            _ => unreachable!(),
        };
        let dir = root.join(format!("deferred-{variant}"));
        let step = if self.tick < 7 {
            self.tick
        } else {
            7 + (self.tick - 7) % 6
        };
        match step {
            0 => {
                fs::create_dir(&small).unwrap();
                fs::write(small.join(START), START_BODY).unwrap();
                fs::write(small.join(TARGET), WORD).unwrap();
                fs::write(small.join("Другая.md"), "Другая").unwrap();
                start(s, &small, w, cx);
            }
            1 => {
                queue(s, w, cx);
                s.q.update(cx, |q, cx| q.set_value("Отмена", w, cx));
                s.refresh(cx);
                assert!(s.pending_hit.is_none());
            }
            2 => {
                assert_eq!(s.tabs[s.active].n.path, START);
                queue(s, w, cx);
                s.open("Другая.md".into(), w, cx);
                assert!(s.pending_hit.is_none());
            }
            3 => {
                assert_eq!(s.tabs[s.active].n.path, "Другая.md");
                s.open(START.into(), w, cx);
                queue(s, w, cx);
                s.tabs[s.active].e.update(cx, |e, cx| {
                    e.replace_and_mark_text_in_range(Some(0..0), "に", Some(1..1), w, cx)
                });
            }
            4 => {
                assert_eq!(s.tabs[s.active].n.path, START);
                assert!(s.tabs[s.active].e.read(cx).is_composing());
                s.tabs[s.active]
                    .e
                    .update(cx, |e, cx| e.replace_text_in_range(None, "", w, cx));
                assert_eq!(s.tabs[s.active].e.read(cx).value().as_ref(), START_BODY);
                queue(s, w, cx);
                s.tabs[s.active]
                    .e
                    .update(cx, |e, cx| e.set_selected_range(0.."Начало".len(), cx));
            }
            5 => {
                assert_eq!(s.tabs[s.active].n.path, START);
                assert_eq!(
                    s.tabs[s.active].e.read(cx).selected_range(),
                    0.."Начало".len()
                );
                queue(s, w, cx);
                let other = root.join("replaced-search");
                fs::create_dir(&other).unwrap();
                fs::write(other.join(START), START_BODY).unwrap();
                fs::write(other.join(TARGET), WORD).unwrap();
                start(s, &other, w, cx);
                assert!(s.pending_hit.is_none());
            }
            6 => {
                assert_eq!(s.tabs[s.active].n.path, START);
                assert!(!s.tabs.iter().any(|t| t.n.path == TARGET));
                assert!(s.back.is_empty() && s.ahead.is_empty());
                assert_eq!(fs::read_to_string(small.join(START)).unwrap(), START_BODY);
                eprintln!(
                    "Deferred search cancellation query, tab, composition, selection and vault OK"
                );
            }
            7 => {
                fs::create_dir(&dir).unwrap();
                fs::write(dir.join(START), START_BODY).unwrap();
                let body = fixture(variant);
                self.rows = body.bytes().filter(|b| *b == b'\n').count();
                fs::write(dir.join(TARGET), body).unwrap();
                start(s, &dir, w, cx);
                s.workspace.wrap = wrap;
                s.workspace.live = live;
                w.on_next_frame(|w, cx| scripted_key("ctrl-shift-f", w, cx));
            }
            8 => {
                s.q.update(cx, |q, cx| q.set_value(WORD, w, cx));
                TREE_POINTS.with_borrow_mut(|p| {
                    p.remove(&197000);
                });
            }
            9 => {
                if s.term != WORD || s.results.is_none() {
                    return false;
                }
                let results = s.results.as_ref().unwrap();
                assert_eq!(results.total, 1);
                assert_eq!(results.groups[0].lines[0].row as usize, rows);
                let Some(pt) = TREE_POINTS.with_borrow(|p| p.get(&197000).copied()) else {
                    cx.notify();
                    return false;
                };
                w.on_next_frame(move |w, cx| {
                    TIMING.with_borrow_mut(|t| {
                        *t = Some(Timing {
                            begin: Instant::now(),
                            row: rows,
                            offset: if variant == 0 {
                                1024 * 1024
                            } else {
                                8 * 1024 * 1024
                            },
                            queued: None,
                            ready: None,
                            applied: None,
                            phases: [None; 3],
                            paint: None,
                        })
                    });
                    live_click(pt, false, w, cx);
                });
            }
            10 => {
                assert_eq!(s.tabs[s.active].n.path, TARGET, "{}", s.status);
                let e = s.tabs[s.active].e.read(cx);
                assert_eq!(&e.value()[e.selected_range()], WORD);
                if !TIMING.with_borrow(|t| {
                    let t = t.as_ref().unwrap();
                    assert!(
                        t.begin.elapsed() < Duration::from_secs(30),
                        "search paint timeout for {rows}"
                    );
                    t.paint.is_some()
                }) {
                    cx.notify();
                    return false;
                }
                let t = TIMING.with_borrow_mut(Option::take).unwrap();
                if matches!(variant, 7 | 9) && std::env::var("CK_WRAP_EXACT").as_deref() == Ok("1")
                {
                    let map = e.display_map();
                    assert!(!s.appearance.mono);
                    self.samples.push(LayoutSample {
                        width: map.wrap_width().unwrap(),
                        size: gpui::px(f32::from(s.appearance.font)),
                        offsets: (0..map.wrap_row_count())
                            .map(|r| map.display_row_column_to_offset(r, 0))
                            .collect(),
                    });
                }
                eprintln!(
                    "search_layout,{variant},{:?},rows={}",
                    e.text_bounds(),
                    e.display_map().wrap_row_count()
                );
                eprintln!(
                    "search_click_us,{rows},{},{},{},{},wrap={wrap},live={live},case={variant},render_us={:?}",
                    t.queued.unwrap().as_micros(),
                    t.ready.unwrap().as_micros(),
                    t.applied.unwrap().as_micros(),
                    t.paint.unwrap().as_micros(),
                    t.phases.map(|p| p.map_or(0, |t| t.as_micros()))
                );
                w.on_next_frame(|w, cx| scripted_key("alt-left", w, cx));
            }
            11 => {
                assert_eq!(s.tabs[s.active].n.path, START);
                assert_eq!(s.ahead.len(), 1);
                assert!(fs::read_to_string(dir.join(TARGET)).unwrap() == fixture(variant));
            }
            12 => {
                if self.tick == 48 + EXTRA {
                    s.workspace.live = true;
                    s.workspace.wrap = true;
                }
            }
            _ => unreachable!(),
        }
        self.tick += 1;
        cx.notify();
        false
    }
}

pub(super) fn exercise(desk: gpui::Entity<Desk>, w: &mut Window) {
    w.on_next_frame(move |w, cx| {
        super::synthetic_input::install(cx);
        let win = w.window_handle();
        desk.update(cx, |_, cx| {
            cx.spawn_in(w, async move |this, cx| {
                let lab = tempfile::tempdir().unwrap();
                let mut check = Check::default();
                let mut exact = ExactCheck::default();
                let exhaustive = std::env::var("CK_WRAP_EXACT").as_deref() == Ok("1");
                let mut modules = super::core_modules::Check::default();
                let mut canvas_hits = super::canvas_hits::Check::default();
                for _ in 0..TICKS + super::core_modules::TICKS + super::canvas_hits::TICKS + 150 {
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    let done = win
                        .update(cx, |_, w, cx| {
                            this.update(cx, |s, cx| {
                                let done = if std::env::var("CK_WRAP_ONLY").as_deref() == Ok("1") {
                                    check.step(lab.path(), s, w, cx)
                                        && (!exhaustive || exact.step(&check.samples, w, cx))
                                } else {
                                    (std::env::var("CK_CANVAS_ONLY").as_deref() == Ok("1")
                                        || (check.step(lab.path(), s, w, cx)
                                            && modules.step(lab.path(), s, w, cx)))
                                        && canvas_hits.step(lab.path(), s, w, cx)
                                };
                                if done {
                                    super::PASSED.store(true, super::Ordering::SeqCst);
                                    w.remove_window();
                                    true
                                } else {
                                    false
                                }
                            })
                            .unwrap()
                        })
                        .unwrap();
                    if done {
                        return;
                    }
                }
                panic!("hit benchmark timeout at {}", check.tick);
            })
            .detach()
        });
    })
}

fn wrap_geometry(cx: &mut Context<Desk>) {
    use gpui::{font, px};
    use gpui_component::input::{DisplayMap, Rope};
    let mut sample = vec![
        "  Текст для переноса: пример с кавычками и отступом.".to_string(),
        "Ёж зимой пишет в блокнот. Его адрес 1234567.".into(),
        "AV To ffi office WAVE https://example.invalid/path?query=1".into(),
        "  a\tтабуляция\tзадача\n👨‍👩‍👧‍👦 e\u{301} 中文 العربية עברית".into(),
        "ЖЩ".repeat(90),
        "А".repeat(272),
        String::new(),
    ];
    for i in 0..45 {
        let c = char::from_u32('А' as u32 + i).unwrap();
        sample.push(format!("{i:05}. {c} и {c} пример"));
        sample.push(format!(
            "{i}. {} Следующий раздел.",
            c.to_string().repeat(3 + i as usize)
        ));
    }
    // A cold small map uses native widths. Compare every row of the large,
    // calibrated map including borderline widths and non-ASCII digits.
    for i in 0..36 {
        sample.push(format!(
            "  Запись {i:03}. Срок 2026-12-{:02}, время 12:{i:02}.",
            i % 31 + 1
        ));
        sample.push(format!("Ёж зимой пишет в блокнот. Его адрес {i:07}."));
        sample.push(format!("Счёт № {i:04} — ١٢٣, １２３, 3\u{301}"));
        sample.push(format!("Значение {i:05}.00 и {i:05}.99 руб."));
        sample.push(format!("ДлинноеСлово{i:030}Конец"));
        sample.push(format!(
            "  Section {i:03}. AV To office 2026-12-01 at 12:{i:02}"
        ));
        sample.push(format!(
            "  Архив {i:03}. Live Preview в 12:{i:02}, editor {i:04}."
        ));
    }
    for i in 0..48 {
        for mixed in [true, false] {
            sample.push(paragraph(i, mixed).trim_end().to_owned());
        }
    }
    let unit = sample.join("\n") + "\n";
    assert!(unit.len() < 65536);
    let copies = 65536usize.div_ceil(unit.len()) + 1;
    let large = Rope::from(unit.repeat(copies));
    let small = Rope::from(unit.clone());
    for size in [13., 16., 21.] {
        let mut map = DisplayMap::new(font("Segoe UI"), px(size), Some(px(820.)));
        map.set_text(&large, cx);
        let phrase = "Ёж зимой пишет в блокнот. Его адрес 1234567.";
        let system = gpui::WindowTextSystem::new(cx.text_system().clone());
        let exact = f32::from(
            system
                .layout_line(
                    phrase,
                    px(size),
                    &[gpui::TextRun {
                        len: phrase.len(),
                        font: font("Segoe UI"),
                        color: gpui::black(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                )
                .width,
        );
        for width in [
            820.,
            224.25,
            497.5,
            121.,
            640.,
            760.,
            exact.next_down(),
            exact,
            exact.next_up(),
        ] {
            let width = Some(px(width));
            map.on_layout_changed(width, cx);
            let mut reference = DisplayMap::new(font("Segoe UI"), px(size), width);
            reference.set_text(&small, cx);
            let rows = reference.wrap_row_count() - 1;
            assert_eq!(map.wrap_row_count(), copies * rows + 1);
            if matches!(width,Some(w) if w==px(224.25) || w==px(121.)) {
                let copy = copies / 2;
                let start = reference.display_row_column_to_offset(1, 0);
                let end = start + unit[start..].chars().next().unwrap().len_utf8();
                assert!(start > 0 && end < unit.find('\n').unwrap());
                let base = unit.len() * copy;
                let at = base + start;
                for change in ["Ёж", "е\u{301}👨‍👩‍👧‍👦\n\n> **日本**", ""] {
                    let mut text = unit.repeat(copies);
                    text.replace_range(at..base + end, change);
                    map.on_text_changed(
                        &Rope::from(text),
                        &(at..base + end),
                        &Rope::from(change),
                        cx,
                    );
                    let mut cold = DisplayMap::new(font("Segoe UI"), px(size), width);
                    let mut block = unit.clone();
                    block.replace_range(start..end, change);
                    cold.set_text(&Rope::from(block), cx);
                    let count = cold.wrap_row_count() - 1;
                    assert_eq!(map.wrap_row_count(), (copies - 1) * rows + count + 1);
                    for i in 0..=count {
                        let offset = base + cold.display_row_column_to_offset(i, 0);
                        let row = copy * rows + i;
                        assert_eq!(map.display_row_column_to_offset(row, 0), offset);
                        assert_eq!(map.offset_to_display_row(offset, false), row);
                    }
                    map.on_text_changed(
                        &large,
                        &(at..at + change.len()),
                        &Rope::from(&unit[start..end]),
                        cx,
                    );
                    assert_eq!(map.wrap_row_count(), copies * rows + 1);
                }
            }
            for copy in 0..copies {
                for row in 0..rows {
                    let expected =
                        reference.display_row_column_to_offset(row, 0) + copy * unit.len();
                    assert_eq!(
                        map.display_row_column_to_offset(copy * rows + row, 0),
                        expected,
                        "{width:?} {size} {copy} {row}"
                    );
                }
            }
        }
    }
    eprintln!("Wrap incremental edits at visual boundaries and inverse edits OK");
    eprintln!("Wrap geometry exact UTF-8 visual row offsets, 3 sizes and 9 widths OK");
}

fn race(step: usize, s: &mut Desk, dir: &Path, w: &mut Window, cx: &mut Context<Desk>) -> bool {
    const OTHER: &str = "Другая.md";
    match step {
        49 => start(s, dir, w, cx),
        50 => {
            let second = s.v.find("Другая", 0, false, || false).groups[0].lines[0].clone();
            queue(s, w, cx);
            s.open_hit(OTHER.into(), second, w, cx);
        }
        51 => {
            assert_eq!(s.tabs[s.active].n.path, OTHER);
            assert!(!s.tabs.iter().any(|t| t.n.path == TARGET));
            assert_eq!(s.back.len(), 1);
            s.action(super::Cmd::GoBack, w, cx);
            s.open(TARGET.into(), w, cx);
            let e = s.tabs[s.active].e.clone();
            s.open(START.into(), w, cx);
            queue(s, w, cx);
            e.update(cx, |e, cx| e.set_value("Новая версия", w, cx));
        }
        52 => {
            assert_eq!(s.tabs[s.active].n.path, START);
            let e = s
                .tabs
                .iter()
                .find(|t| t.n.path == TARGET)
                .unwrap()
                .e
                .clone();
            assert_eq!(e.read(cx).value().as_ref(), "Новая версия");
            assert!(s.back.is_empty() && s.ahead.len() == 1);
            // Autosave may have persisted the simulated edit between ticks.
            // Verify that version, then save the restored fixture before searching again.
            assert!(s.sync(w, cx), "{}", s.status);
            assert_eq!(
                fs::read_to_string(dir.join(TARGET)).unwrap(),
                "Новая версия"
            );
            e.update(cx, |e, cx| e.set_value(WORD, w, cx));
            assert!(s.sync(w, cx), "{}", s.status);
            assert_eq!(fs::read_to_string(dir.join(TARGET)).unwrap(), WORD);
            queue(s, w, cx);
            s.detach_editor(e.entity_id(), None, w, cx);
        }
        53 => {
            let Some(&h) = s.popouts.first() else {
                return false;
            };
            assert_eq!(s.tabs[s.active].n.path, START);
            let tab = s.window_tab(h).unwrap();
            assert_eq!(tab.n.path, TARGET);
            assert_eq!(tab.e.read(cx).selected_range(), 0..0);
            h.update(cx, |_, other, cx| {
                assert_eq!(other.display(cx).unwrap().id(), w.display(cx).unwrap().id());
                other.on_next_frame(|win, cx| scripted_key("ctrl-shift-w", win, cx))
            })
            .unwrap();
        }
        54 => {
            if !s.popouts.is_empty() {
                return false;
            }
            assert_eq!(s.tabs[s.active].n.path, START);
            assert!(s.back.is_empty() && s.ahead.len() == 1);
            assert_eq!(fs::read_to_string(dir.join(TARGET)).unwrap(), WORD);
            eprintln!(
                "Deferred search superseded by second hit, destination edit and window transfer OK"
            );
        }
        55 => wrap_geometry(cx),
        _ => unreachable!(),
    }
    true
}

struct LayoutSample {
    width: Pixels,
    size: Pixels,
    offsets: Vec<usize>,
}

/// Short maps bypass calibration and the numbered-layout cache. Split only
/// at source newlines so each reference has the same shaping context.
#[derive(Default)]
struct ExactCheck {
    sample: usize,
    text: String,
    byte: usize,
    row: usize,
}
impl ExactCheck {
    fn step(&mut self, samples: &[LayoutSample], w: &Window, cx: &mut Context<Desk>) -> bool {
        use gpui::font;
        assert_eq!(samples.len(), 2);
        use gpui_component::input::{DisplayMap, Rope};
        assert_ne!(
            w.display(cx).unwrap().id(),
            cx.primary_display().unwrap().id()
        );
        let Some(&case) = [7, 9].get(self.sample) else {
            return true;
        };
        let sample = &samples[self.sample];
        if self.byte == 0 {
            self.text = fixture(case);
            eprintln!(
                "Exact paragraph metrics case={case} width={:?} size={:?}",
                sample.width, sample.size
            );
        }
        let end = if self.text.len() - self.byte < 65536 {
            self.text.len()
        } else {
            self.byte
                + self.text.as_bytes()[self.byte..self.byte + 65535]
                    .iter()
                    .rposition(|b| *b == b'\n')
                    .unwrap()
                + 1
        };
        let chunk = &self.text[self.byte..end];
        assert!(chunk.len() < 65536);
        let mut reference = DisplayMap::new(font("Segoe UI"), sample.size, Some(sample.width));
        reference.set_text(&Rope::from(chunk), cx);
        let count = reference.wrap_row_count() - usize::from(chunk.ends_with('\n'));
        for r in 0..count {
            let offset = self.byte + reference.display_row_column_to_offset(r, 0);
            assert_eq!(
                sample.offsets[self.row], offset,
                "case {case}, row {}",
                self.row
            );
            self.row += 1;
        }
        self.byte = end;
        if end == self.text.len() {
            assert_eq!(self.row, sample.offsets.len());
            eprintln!(
                "Exact paragraph wrap OK case={case} rows={} bytes={end}",
                self.row
            );
            self.sample += 1;
            self.byte = 0;
            self.row = 0;
        }
        false
    }
}
