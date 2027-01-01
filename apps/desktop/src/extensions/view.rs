use super::*;
use gpui_component::input::Rope;
use serde_json::{Value, json};
use std::collections::VecDeque;
use vault::extensions::{Event as Signal, Widget};

mod active;
mod watch;
mod window;

#[derive(Default)]
struct Activity {
    counts: std::collections::BTreeMap<Signal, u64>,
    sequence: u64,
    log: VecDeque<Entry>,
}

struct Entry {
    sequence: u64,
    event: Signal,
    path: Option<String>,
    previous_path: Option<String>,
    view_kind: Option<&'static str>,
}

impl Activity {
    fn record(
        &mut self,
        widgets: &[Widget],
        event: Signal,
        path: Option<&str>,
        previous: Option<&str>,
        view_kind: Option<&'static str>,
    ) {
        let log = widgets
            .iter()
            .any(|w| matches!(w, Widget::Activity{events} if events.contains(&event)));
        let count = widgets
            .iter()
            .any(|w| matches!(w, Widget::Counter{event:key,..} if *key==event));
        if log || count {
            self.sequence = self.sequence.saturating_add(1);
        }
        if log {
            self.log.push_front(Entry {
                sequence: self.sequence,
                event,
                path: path.map(str::to_owned),
                previous_path: previous.map(str::to_owned),
                view_kind,
            });
            self.log.truncate(32);
        }
        if count {
            let n = self.counts.entry(event).or_default();
            *n = n.saturating_add(1);
        }
    }
}

type Ranges = Vec<(std::ops::Range<usize>, bool)>;

struct Selection {
    line: usize,
    column: usize,
    column_utf16: usize,
    cursors: usize,
    fragments: usize,
    characters: usize,
}

struct NoteState {
    ranges: Option<Ranges>,
    phase: Option<&'static str>,
    path: String,
    revision: String,
    editor: EntityId,
    surface: Option<u64>,
    text: Rope,
    mode: &'static str,
    conflict: bool,
}
impl NoteState {
    fn selection(&self) -> Option<Selection> {
        let ranges = self.ranges.as_ref()?;
        let (primary, reversed) = ranges.first()?;
        let head = if *reversed {
            primary.start
        } else {
            primary.end
        };
        let (line, column_utf16, column) = crate::status::cursor_coordinates(&self.text, head);
        Some(Selection {
            line,
            column,
            column_utf16,
            cursors: ranges.len(),
            fragments: ranges.iter().filter(|(r, _)| !r.is_empty()).count(),
            characters: ranges
                .iter()
                .map(|(r, _)| {
                    self.text.byte_to_char_idx(r.end) - self.text.byte_to_char_idx(r.start)
                })
                .sum(),
        })
    }
}

// Do not retain source CSS, font lists, snippet names or filesystem paths.
// The revision also distinguishes palettes with identical visible metrics.
#[derive(PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AppearanceInfo {
    revision: u64,
    theme: &'static str,
    system_theme: bool,
    accent: String,
    font_size_px: u8,
    line_height: Option<f32>,
    interface_zoom_percent: u16,
    custom_css: bool,
}

impl AppearanceInfo {
    fn capture(d: &Desk) -> Self {
        let a = &d.appearance;
        Self {
            revision: d.appearance_revision,
            theme: if a.light { "light" } else { "dark" },
            system_theme: a.system_theme,
            accent: crate::tree_style::hex(d.accent()),
            font_size_px: a.note_font(),
            line_height: a.note_line_height(),
            interface_zoom_percent: a.interface_zoom(),
            custom_css: !a.theme_colors.is_empty(),
        }
    }

    fn label(&self, lang: vault::UiLanguage) -> String {
        let theme = if self.theme == "light" {
            lang.text("Светлая тема", "Light theme")
        } else {
            lang.text("Тёмная тема", "Dark theme")
        };
        format!(
            "{theme} · {} · {} px · {}%{}",
            self.accent,
            self.font_size_px,
            self.interface_zoom_percent,
            if self.custom_css { " · CSS" } else { "" }
        )
    }
}

fn module_states(d: &Desk) -> Vec<(&'static str, bool)> {
    d.workspace
        .module_switches()
        .map(|(setting, _, enabled)| (setting, enabled))
        .collect()
}

struct Snapshot {
    modules: Option<Vec<(&'static str, bool)>>,
    note: Option<NoteState>,
    active: Option<active::Active>,
    workspace: Option<active::Workspace>,
    appearance: Option<AppearanceInfo>,
    light: bool,
    tabs: usize,
}
impl Snapshot {
    fn new(d: &Desk, widgets: &[Widget], previous: Option<&Self>, cx: &App) -> Self {
        let subscribed = |signal| {
            widgets.iter().any(|w| match w {
                Widget::Counter { event, .. } => *event == signal,
                Widget::Activity { events } => events.contains(&signal),
                _ => false,
            })
        };
        let selection = subscribed(Signal::SelectionChanged)
            || widgets.iter().any(|w| matches!(w, Widget::Selection {}));
        let save = subscribed(Signal::SaveStateChanged)
            || widgets.iter().any(|w| matches!(w, Widget::SaveState {}));
        let active = subscribed(Signal::ActiveViewChanged)
            || widgets.iter().any(|w| matches!(w, Widget::ActiveView {}));
        let modules = subscribed(Signal::ModulesChanged)
            || widgets.iter().any(|w| matches!(w, Widget::Modules {}));
        let appearance = subscribed(Signal::AppearanceChanged)
            || widgets.iter().any(|w| matches!(w, Widget::Appearance {}));
        let workspace = subscribed(Signal::LayoutChanged)
            || widgets.iter().any(|w| matches!(w, Widget::Workspace {}));
        let link = d.selected_link(false);
        let note = d
            .visible_note()
            .filter(|t| !t.opening && (t.popout.is_none() || link.is_some()))
            .map(|t| {
                // A mirror shares the writer's revision and save state but
                // has its own cursor, selection and editing mode.
                let mirror = link.and_then(|l| l.editor());
                let editor = mirror.as_ref().unwrap_or(&t.e).read(cx);
                let text = editor.committed_text().clone();
                // Linked views edit the writer's source/live mode even if
                // the writer is reading. A pending style refresh is not a mode change.
                let mode = if link.is_none() && t.reading {
                    "reading"
                } else if d.note_live(t) {
                    "live"
                } else {
                    "source"
                };
                let ranges = if !selection || (link.is_some() && mirror.is_none()) {
                    None
                } else if editor.is_composing() {
                    previous
                        .and_then(|s| s.note.as_ref())
                        .filter(|n| {
                            n.editor == t.e.entity_id()
                                && n.path == t.n.path
                                && n.surface == link.map(|l| l.visit_id)
                                && ropey::extra::esoterica::ropes_are_instances(&n.text, &text)
                        })
                        .and_then(|n| n.ranges.clone())
                } else {
                    Some(editor.selections())
                };
                NoteState {
                    path: t.n.path.clone(),
                    revision: t.n.rev.clone(),
                    editor: t.e.entity_id(),
                    surface: link.map(|l| l.visit_id),
                    text,
                    phase: save.then(|| d.save_phase(t, cx)),
                    ranges,
                    mode,
                    conflict: t.conflict.is_some(),
                }
            });
        Self {
            note,
            active: active.then(|| active::Active::read(d)),
            workspace: workspace.then(|| active::Workspace::read(d)),
            appearance: appearance.then(|| AppearanceInfo::capture(d)),
            modules: modules.then(|| module_states(d)),
            light: d.appearance.light,
            tabs: d.tabs.len(),
        }
    }
    fn changes(&self, next: &Self, mut send: impl FnMut(Signal)) {
        match (&self.note, &next.note) {
            (Some(a), Some(b)) if a.editor == b.editor && a.path == b.path => {
                if a.surface == b.surface
                    && !ropey::extra::esoterica::ropes_are_instances(&a.text, &b.text)
                {
                    send(Signal::DocumentChanged);
                }
                if a.ranges.is_some() && b.ranges.is_some() && a.ranges != b.ranges {
                    send(Signal::SelectionChanged);
                }
                if a.phase != b.phase {
                    send(Signal::SaveStateChanged);
                }
                if a.revision != b.revision {
                    send(Signal::RevisionChanged);
                }
                if a.conflict != b.conflict {
                    send(Signal::ConflictChanged);
                }
                if a.mode != b.mode {
                    send(Signal::ModeChanged);
                }
            }
            (None, None) => {}
            _ => send(Signal::ActiveNote),
        }
        if self.active != next.active {
            send(Signal::ActiveViewChanged);
        }
        if self.workspace != next.workspace {
            send(Signal::LayoutChanged);
        }
        if self.modules != next.modules {
            send(Signal::ModulesChanged);
        }
        if self.appearance != next.appearance {
            send(Signal::AppearanceChanged);
        }
        if self.light != next.light {
            send(Signal::ThemeChanged);
        }
        if self.tabs != next.tabs {
            send(Signal::TabsChanged);
        }
    }
}

pub(crate) struct View {
    session: Arc<()>,
    instance: Arc<u64>,
    monitor: Option<watch::Monitor>,
    hosting: window::Hosting,
    activity: Activity,
    package: String,
    version: String,
    command: String,
    snapshot: Snapshot,
    activation: u64,
}

fn definition<'a>(
    d: &'a Desk,
    id: &str,
    key: &str,
) -> Option<(&'a Package, &'a Command, &'a [Widget])> {
    let p = &d
        .workspace
        .extensions
        .iter()
        .find(|e| e.enabled && e.package.id == id)?
        .package;
    let c = p.commands.iter().find(|c| c.id == key)?;
    let Action::View { widgets } = &c.action else {
        return None;
    };
    Some((p, c, widgets))
}

impl View {
    fn resolve<'a>(&self, d: &'a Desk) -> Option<(&'a Package, &'a Command, &'a [Widget])> {
        if !Arc::ptr_eq(&self.session, &d.vault_session) {
            return None;
        }
        definition(d, &self.package, &self.command).filter(|(p, _, _)| p.version == self.version)
    }
    fn metrics(&self) -> Option<(usize, usize)> {
        let text = &self.snapshot.note.as_ref()?.text;
        Some((
            text.len_chars(),
            text.byte_to_line_idx(text.len(), ropey::LineType::LF) + 1,
        ))
    }
    fn controls(&self, d: &Desk, package: &Package, keys: &[String]) -> Vec<(String, Cmd, bool)> {
        keys.iter()
            .filter_map(|key| {
                let c = package.commands.iter().find(|c| c.id == *key)?;
                let cmd = Cmd::Extension(package.id.clone(), Box::new(c.clone()));
                let enabled = d.enabled(&cmd);
                Some((c.name.clone(), cmd, enabled))
            })
            .collect()
    }
}

impl Desk {
    pub(crate) fn toggle_package_view(&mut self, id: &str, key: &str, cx: &mut Context<Self>) {
        if self.package_view.as_ref().is_some_and(|view| {
            view.package == id && view.command == key && view.resolve(self).is_some()
        }) {
            self.package_view = None;
        } else if let Some((package, _, widgets)) = definition(self, id, key) {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let instance = Arc::new(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
            self.package_view = Some(View {
                session: self.vault_session.clone(),
                hosting: Default::default(),
                monitor: watch::Monitor::start(&self.v, widgets, instance.clone(), cx),
                instance,
                activity: Default::default(),
                package: id.into(),
                version: package.version.clone(),
                command: key.into(),
                snapshot: Snapshot::new(self, widgets, None, cx),
                activation: 0,
            });
        }
        cx.notify();
    }

    pub(crate) fn sync_package_view(&mut self, cx: &App) {
        let Some(mut view) = self.package_view.take() else {
            return;
        };
        let Some((_, _, widgets)) = view.resolve(self) else {
            return;
        };
        let next = Snapshot::new(self, widgets, Some(&view.snapshot), cx);
        if view.snapshot.active != next.active {
            view.activation = view.activation.saturating_add(1);
        }
        view.snapshot.changes(&next, |event| {
            let (path, previous, kind) = if event == Signal::ActiveViewChanged {
                (
                    next.active.as_ref().and_then(|a| a.path.as_deref()),
                    view.snapshot
                        .active
                        .as_ref()
                        .and_then(|a| a.path.as_deref()),
                    next.active.as_ref().map(|a| a.kind),
                )
            } else if matches!(event, Signal::AppearanceChanged | Signal::ModulesChanged) {
                (None, None, None)
            } else {
                (next.note.as_ref().map(|n| n.path.as_str()), None, None)
            };
            view.activity.record(widgets, event, path, previous, kind);
        });
        view.snapshot = next;
        self.package_view = Some(view);
    }

    fn same_package_view(&self, instance: &Arc<u64>) -> bool {
        self.package_view
            .as_ref()
            .is_some_and(|v| Arc::ptr_eq(&v.instance, instance) && v.resolve(self).is_some())
    }

    pub(crate) fn package_view_panel(&self, view: &View, w: &Window, cx: &Context<Self>) -> Div {
        let Some((package, command, widgets)) = view.resolve(self) else {
            return div();
        };
        let lang = self.appearance.language;
        let instance = view.instance.clone();
        let hover = self.chrome_hover();
        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .child(
                div()
                    .text_color(self.muted_text())
                    .truncate()
                    .child(package.name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(command.name.clone()),
            );
        let docked = view.docked();
        let place = if docked {
            lang.text("В отдельное окно", "Detach panel")
        } else {
            lang.text("Вернуть в главное окно", "Dock panel")
        };
        let stamp = instance.clone();
        let pending = view.hosting.opening;
        header = header.child(
            div()
                .id("package-float")
                .role(Role::Button)
                .aria_label(place)
                .tab_index(0)
                .px_2()
                .rounded_sm()
                .child(if pending {
                    "…"
                } else if docked {
                    "↗"
                } else {
                    "↙"
                })
                .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(place).build(w, cx))
                .when(!pending, |d| {
                    d.cursor_pointer()
                        .hover(move |d| d.bg(hover))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if !s.same_package_view(&stamp) || s.mcp_dialog_open() {
                                return;
                            }
                            let result = if docked {
                                s.float_package_view(w, cx)
                            } else {
                                s.dock_package_view(cx)
                            };
                            if result.is_err() {
                                s.status = s
                                    .appearance
                                    .language
                                    .text("Перенос панели недоступен", "Cannot move the panel")
                                    .into();
                                cx.notify();
                            }
                        }))
                }),
        );
        if !view.activity.log.is_empty() || !view.activity.counts.is_empty() {
            let stamp = instance.clone();
            let clear = lang.text("Очистить журнал", "Clear activity");
            header = header.child(
                div()
                    .id("package-clear")
                    .role(Role::Button)
                    .aria_label(clear)
                    .tab_index(0)
                    .px_2()
                    .cursor_pointer()
                    .rounded_sm()
                    .hover(move |d| d.bg(hover))
                    .child(clear)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.same_package_view(&stamp)
                            && let Some(view) = &mut s.package_view
                        {
                            view.activity.log.clear();
                            view.activity.counts.clear();
                            cx.notify();
                        }
                    })),
            );
        }
        header = header.child(
            div()
                .id("package-close")
                .role(Role::Button)
                .aria_label(lang.text("Закрыть панель пакета", "Close package view"))
                .tab_index(0)
                .px_2()
                .cursor_pointer()
                .rounded_sm()
                .hover(move |d| d.bg(hover))
                .child("×")
                .on_click(cx.listener(move |s, _, _, cx| {
                    if s.same_package_view(&instance) {
                        s.package_view = None;
                        cx.notify();
                    }
                })),
        );
        let mut body = div()
            .id("package-widgets")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_3()
            .pb_2();
        if let Some(monitor) = &view.monitor {
            let status = match monitor.state {
                "starting" => {
                    lang.text("Подключаем события хранилища…", "Connecting vault events…")
                }
                "active" => lang.text("События хранилища подключены", "Watching vault changes"),
                "incomplete" => lang.text(
                    "Часть событий пропущена. Откройте панель заново.",
                    "Some changes were missed. Reopen this panel.",
                ),
                _ => lang.text(
                    "События хранилища недоступны. Откройте панель заново.",
                    "Vault events unavailable. Reopen this panel.",
                ),
            };
            body = body.child(div().text_xs().text_color(self.muted_text()).child(status));
        }
        let note = view.snapshot.note.as_ref();
        for (index, widget) in widgets.iter().enumerate() {
            let mut section = div().py_1();
            section = match widget {
                Widget::Text { text } => section.child(text.clone()),
                Widget::ActiveView {} => section.child(
                    view.snapshot
                        .active
                        .as_ref()
                        .map(|v| v.label(lang))
                        .unwrap_or_default(),
                ),
                Widget::Modules {} => {
                    use crate::command_modules::Owner;
                    let mut list = div().flex().flex_col().gap_1();
                    let owners = vault::editor_import::Module::all()
                        .map(Owner::Builtin)
                        .chain([Owner::Publish, Owner::Pair]);
                    for (owner, (_, enabled)) in owners.zip(view.snapshot.modules.iter().flatten())
                    {
                        let state = if *enabled {
                            lang.text("Вкл.", "On")
                        } else {
                            lang.text("Выкл.", "Off")
                        };
                        list = list.child(
                            div()
                                .flex()
                                .justify_between()
                                .gap_2()
                                .text_xs()
                                .child(owner.title(lang))
                                .child(state),
                        );
                    }
                    section.child(list)
                }
                Widget::Appearance {} => section.child(
                    view.snapshot
                        .appearance
                        .as_ref()
                        .map(|a| a.label(lang))
                        .unwrap_or_default(),
                ),
                Widget::Workspace {} => section.child(
                    view.snapshot
                        .workspace
                        .as_ref()
                        .map(|v| v.label(lang))
                        .unwrap_or_default(),
                ),
                Widget::Note {} => section.child(match note {
                    None => lang
                        .text("Нет активной заметки", "No active note")
                        .to_owned(),
                    Some(n) => format!(
                        "{} · {}{}",
                        n.path,
                        match n.mode {
                            "reading" => lang.text("Чтение", "Reading"),
                            "live" => lang.text("Предпросмотр", "Live Preview"),
                            _ => lang.text("Исходный текст", "Source"),
                        },
                        if n.conflict {
                            lang.text(" · Конфликт", " · Conflict")
                        } else {
                            ""
                        }
                    ),
                }),
                Widget::Selection {} => section.child(match note.and_then(NoteState::selection) {
                    None => lang
                        .text("Позиция недоступна", "Position unavailable")
                        .to_owned(),
                    Some(s) => format!(
                        "{} {} · {} {} · {} {} · {} {} · {} {}",
                        lang.text("Строка", "Line"),
                        s.line,
                        lang.text("Столбец UTF-16", "UTF-16 column"),
                        s.column_utf16,
                        lang.text("Курсоров", "Cursors"),
                        s.cursors,
                        lang.text("Фрагментов", "Fragments"),
                        s.fragments,
                        lang.text("Выбрано символов", "Selected characters"),
                        s.characters
                    ),
                }),
                Widget::SaveState {} => section.child(match note.and_then(|n| n.phase) {
                    None => lang.text("Нет активной заметки", "No active note"),
                    Some(phase) => self
                        .phase_label(phase)
                        .unwrap_or(lang.text("Сохранено", "Saved")),
                }),
                Widget::Metrics {} => {
                    let mut line = format!(
                        "{} {}",
                        lang.text("Вкладок заметок", "Note tabs"),
                        view.snapshot.tabs
                    );
                    if let Some((chars, lines)) = view.metrics() {
                        line.push_str(&format!(
                            " · {} {} · {} {}",
                            lang.text("Строк", "Lines"),
                            lines,
                            lang.text("Символов", "Characters"),
                            chars
                        ));
                    }
                    section.text_color(self.muted_text()).child(line)
                }
                Widget::Actions { commands } => {
                    let mut row = section.flex().flex_wrap().gap_2();
                    for (i, (title, cmd, enabled)) in view
                        .controls(self, package, commands)
                        .into_iter()
                        .enumerate()
                    {
                        let stamp = view.instance.clone();
                        row = row.child(
                            div()
                                .id(("package-action", index * 16 + i))
                                .role(Role::Button)
                                .aria_label(title.clone())
                                .rounded_md()
                                .bg(self.panel_active())
                                .px_2()
                                .py_1()
                                .child(title)
                                .when(!enabled, |d| d.opacity(0.5))
                                .when(enabled, |d| {
                                    d.tab_index(0)
                                        .cursor_pointer()
                                        .hover(move |d| d.bg(hover))
                                        .on_click(cx.listener(move |s, _, w, cx| {
                                            s.package_button(&stamp, &cmd, w, cx);
                                        }))
                                }),
                        );
                    }
                    row
                }
                Widget::Counter { event, label } => section.child(format!(
                    "{} · {}",
                    label,
                    view.activity.counts.get(event).copied().unwrap_or_default()
                )),
                Widget::Activity { .. } => {
                    let mut list = section.text_color(self.muted_text());
                    if view.activity.log.is_empty() {
                        list = list.child(lang.text("Событий пока нет", "No activity yet"));
                    }
                    for entry in &view.activity.log {
                        let previous = entry
                            .previous_path
                            .as_ref()
                            .map(|p| format!("{p} → "))
                            .unwrap_or_default();
                        let label = format!(
                            "{} · {} · {previous}{}",
                            entry.sequence,
                            entry.event.title(lang),
                            entry.path.as_deref().or(entry.view_kind).unwrap_or("—")
                        );
                        list = list.child(div().child(label));
                    }
                    list
                }
            };
            body = body.child(section);
        }
        div()
            .flex_none()
            .flex()
            .flex_col()
            .when(docked, |d| {
                d.h(px(
                    (f32::from(w.viewport_size().height) * 0.24).clamp(72., 210.)
                ))
            })
            .when(!docked, |d| d.size_full())
            .border_t_1()
            .border_color(self.chrome_line())
            .bg(self.panel())
            .text_color(self.normal_text())
            .text_sm()
            .child(header)
            .child(body)
    }

    pub(crate) fn package_view_state(&mut self, cx: &App) -> Value {
        self.sync_package_view(cx);
        let Some(view) = &self.package_view else {
            return json!({"open":false});
        };
        let Some((package, command, widgets)) = view.resolve(self) else {
            return json!({"open":false});
        };
        let mut items = Vec::new();
        for widget in widgets {
            items.push(match widget{
                Widget::ActiveView{}=>json!({"type":"activeView","kind":view.snapshot.active.as_ref().map(|a|a.kind),
                    "path":view.snapshot.active.as_ref().and_then(|a|a.path.as_deref())}),
                Widget::Modules{}=>json!({"type":"modules","items":view.snapshot.modules.iter().flatten()
                    .map(|(setting, enabled)|json!({"setting":setting,"enabled":enabled})).collect::<Vec<_>>()}),
                Widget::Appearance{}=>json!({"type":"appearance","appearance":view.snapshot.appearance.as_ref()}),
                Widget::Workspace{}=>json!({"type":"workspace","layout":view.snapshot.workspace.as_ref().map(|l|json!({
                    "groups":l.groups,"activeGroup":l.active,"leftVisible":l.left,"rightVisible":l.right,"stacked":l.stacked
                }))}),
                Widget::Note{}=>json!({"type":"note","note":view.snapshot.note.as_ref().map(|n|json!({"path":n.path,"reading":n.mode=="reading","mode":n.mode,"conflict":n.conflict}))}),
                Widget::Selection{}=>json!({"type":"selection","selection":view.snapshot.note.as_ref().and_then(NoteState::selection).map(|s| json!({
                    "line":s.line,"column":s.column,"columnUtf16":s.column_utf16,"cursors":s.cursors,"fragments":s.fragments,"characters":s.characters
                }))}),
                Widget::SaveState{}=>json!({"type":"saveState","phase":view.snapshot.note.as_ref().and_then(|n|n.phase)}),
                Widget::Metrics{}=>json!({"type":"metrics","tabs":view.snapshot.tabs,"characters":view.metrics().map(|m|m.0),"lines":view.metrics().map(|m|m.1)}),
                Widget::Actions{commands}=>json!({"type":"actions","items":view.controls(self,package,commands).into_iter().zip(commands).map(|((name,_,enabled),id)|json!({"id":id,"name":name,"enabled":enabled})).collect::<Vec<_>>()}),
                Widget::Activity{events}=>json!({"type":"activity","events":events,"items":view.activity.log.iter().map(|item|json!({
                    "sequence":item.sequence,"event":item.event,"path":item.path,"previousPath":item.previous_path,"viewKind":item.view_kind
                })).collect::<Vec<_>>()}),
                Widget::Counter{event,label}=>json!({"type":"counter","event":event,"label":label,"count":view.activity.counts.get(event).copied().unwrap_or_default()}),
                Widget::Text{..}=>json!(widget),
            });
        }
        let mut report = json!({"open":true,"id":package.id,"version":package.version,"command":command.id,
            "widgets":items,"host":if view.hosting.opening {"opening"}else if view.docked() {"main"}else{"window"},"vaultWatch":view.monitor.as_ref().map(|m|m.state),"canClear":!view.activity.log.is_empty() || !view.activity.counts.is_empty()});
        report["token"] = json!(crate::mcp_session::digest_hex(&format!(
            "{:p}/{}/{}/{}/{report}",
            Arc::as_ptr(&view.session),
            view.instance,
            view.activation,
            view.activity.sequence
        )));
        report
    }

    pub(crate) fn package_view_control(
        &mut self,
        op: &str,
        a: &Value,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let report = self.package_view_state(cx);
        if self.mcp_dialog_open()
            || report["open"] != true
            || a["token"] != report["token"]
            || a["reviewed"] != true
        {
            return Err("Review the current package view and close dialogs first");
        }
        if op == "detachView" {
            self.float_package_view(w, cx)?;
        } else if op == "dockView" {
            self.dock_package_view(cx)?;
        } else if op == "clearActivity" {
            if report["canClear"] != true {
                return Err("No activity to clear");
            }
            let view = self.package_view.as_mut().unwrap();
            view.activity.log.clear();
            view.activity.counts.clear();
        } else if op == "closeView" {
            self.package_view = None;
        } else {
            return Err("Unknown panel action");
        }
        cx.notify();
        Ok(self.package_view_state(cx))
    }
}
