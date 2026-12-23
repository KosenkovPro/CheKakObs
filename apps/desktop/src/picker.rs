use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) enum Mode {
    Property(properties::Edit),
    NewFolder,
    NewCanvas,
    Base {
        folder: String,
        target: Option<Box<bases::InsertTarget>>,
    },
    Web,
    Palette,
    Slash(super::slash::Target),
    Quick,
    Compose(vault::ComposeRequest),
    Links {
        paths: Vec<String>,
        link: String,
    },
    Templates {
        paths: Vec<String>,
        target: String,
        revision: String,
    },
}
pub(super) struct Picker {
    pub input: Entity<InputState>,
    _subscription: Subscription,
    previous: Option<FocusHandle>,
    pub(super) mode: Mode,
    query: String,
    pub(super) error: String,
    pub(super) pending: bool,
    pub(super) review: Option<vault::Composition>,
    pub(super) cancel: Arc<AtomicBool>,
    scroll: ScrollHandle,
    pub index: usize,
    pub rows: Vec<(String, Cmd)>,
    recent: std::collections::HashSet<String>,
}
impl Drop for Picker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed)
    }
}
impl Desk {
    pub(super) fn start_picker(&mut self, mode: Mode, w: &mut Window, cx: &mut Context<Self>) {
        let previous = self
            .picker
            .take()
            .map(|p| p.previous.clone())
            .unwrap_or_else(|| w.focused(cx));
        let initial = match &mode {
            Mode::Base { folder, .. } => folder.clone(),
            Mode::Web => self
                .web
                .active
                .map(|i| self.web.items[i].url.clone())
                .unwrap_or_default(),
            Mode::Property(edit) => edit.value.clone(),
            _ => String::new(),
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(match &mode {
                    Mode::Property(edit)
                        if edit.extra.is_some() || edit.op == vault::properties::Action::Rename =>
                    {
                        "Имя свойства"
                    }
                    Mode::Property(_) => "Значение свойства",
                    Mode::Web => "https://…",
                    Mode::Base { .. } => "Название базы или путь в существующей папке",
                    Mode::NewCanvas => "Название холста или путь в существующей папке",
                    Mode::NewFolder => "Имя папки или путь внутри хранилища",
                    Mode::Compose(_) => "Заметка или путь для нового файла",
                    Mode::Quick => "Введите название, путь или псевдоним",
                    Mode::Links { .. } => "Уточните путь к заметке",
                    Mode::Slash(_) => "Введите команду",
                    Mode::Palette => "Найти команду или сочетание клавиш",
                    Mode::Templates { .. } => "Найти шаблон по названию или пути",
                })
                .default_value(initial.clone())
        });
        let subscription = cx.observe(&input, |s, q, cx| {
            let value = q.read(cx).value();
            if s.picker
                .as_ref()
                .is_some_and(|p| p.input == q && p.query != value.as_ref())
            {
                s.filter_picker(value.to_string(), 0, cx)
            }
        });
        self.picker = Some(Picker {
            input: input.clone(),
            previous,
            mode,
            query: String::new(),
            error: String::new(),
            pending: false,
            review: None,
            _subscription: subscription,
            cancel: Arc::default(),
            scroll: ScrollHandle::new(),
            index: 0,
            rows: vec![],
            recent: Default::default(),
        });
        input.update(cx, |q, cx| q.focus(w, cx));
        self.filter_picker(initial, 0, cx)
    }
    pub(super) fn filter_picker(&mut self, query: String, offset: usize, cx: &mut Context<Self>) {
        let mode = &self.picker.as_ref().unwrap().mode;
        let quick = matches!(mode, Mode::Quick | Mode::Compose(_));
        let commands = match mode {
            Mode::Web
            | Mode::Quick
            | Mode::Compose(_)
            | Mode::NewCanvas
            | Mode::Base { .. }
            | Mode::NewFolder
            | Mode::Property(_) => {
                vec![]
            }
            Mode::Palette | Mode::Slash(_) => self.commands(&query),
            Mode::Links { paths, link } => {
                let filter = query.to_lowercase();
                paths
                    .iter()
                    .filter(|p| p.to_lowercase().contains(&filter))
                    .map(|p| (p.clone(), Cmd::Follow(p.clone(), link.clone())))
                    .collect()
            }
            Mode::Templates {
                paths,
                target,
                revision,
            } => {
                let filter = query.to_lowercase();
                paths
                    .iter()
                    .filter(|p| p.to_lowercase().contains(&filter))
                    .map(|p| {
                        let (dir, name) = p.rsplit_once('/').unwrap_or(("", p));
                        (
                            format!("{}   {dir}", name.trim_end_matches(".md")),
                            Cmd::InsertTemplate(p.clone(), target.clone(), revision.clone()),
                        )
                    })
                    .collect()
            }
        };
        let p = self.picker.as_mut().unwrap();
        p.review = None;
        p.query = query.clone();
        p.error.clear();
        p.index = 0;
        p.scroll = ScrollHandle::new();
        p.rows = commands;
        p.pending = quick;
        cx.notify();
        if !quick {
            return;
        }
        p.cancel.store(true, Ordering::Relaxed);
        p.cancel = Arc::default();
        let cancel = p.cancel.clone();
        let v = self.v.clone();
        let source = if let Mode::Compose(r) = &p.mode {
            Some(r.from.clone())
        } else {
            None
        };
        let boards = self.workspace.canvas && source.is_none();
        let bases = self.workspace.bases && source.is_none();
        let excluded =
            vault::Exclusions::parse(&self.workspace.search.excluded).unwrap_or_default();
        let index = self.quick_index.clone();
        let mut recent = self.recent_documents.clone();
        if query.trim().is_empty() {
            let active = self
                .pdf
                .active
                .as_ref()
                .map(|t| &t.path)
                .or_else(|| self.board.as_ref().map(|t| &t.path))
                .or_else(|| self.base.as_ref().map(|t| &t.path))
                .or_else(|| self.tabs.get(self.active).map(|t| &t.n.path));
            recent.retain(|p| Some(p) != active);
        }
        let token = cancel.clone();
        let (tx, rx) = async_channel::bounded(2);
        let task = cx.background_executor().spawn(async move {
            let cancelled = || token.load(Ordering::Relaxed);
            if let Some(from) = source {
                let hits = v
                    .quick_filtered(&query, offset, 201, (false, false), &excluded, cancelled)
                    .into_iter()
                    .filter(|path| *path != from)
                    .map(|path| vault::quick::Hit {
                        path,
                        alias: None,
                        recent: false,
                    })
                    .collect::<Vec<_>>();
                let _ = tx.send(hits).await;
                return;
            }
            let request = vault::quick::Request {
                query: &query,
                offset,
                limit: 201,
                recent: &recent,
                canvas: boards,
                bases,
                excluded: &excluded,
            };
            let hits = index.stream(&v, &request, true, cancelled, |items| {
                let _ = tx.try_send(items);
            });
            let _ = tx.send(hits).await;
        });
        cx.spawn(async move |this, cx| {
            while let Ok(hits) = rx.recv().await {
                let _ = this.update(cx, |s, cx| {
                    let Some(p) = s
                        .picker
                        .as_mut()
                        .filter(|p| Arc::ptr_eq(&cancel, &p.cancel))
                    else {
                        return;
                    };
                    let previous = if p.index > 0 {
                        p.rows.get(p.index).and_then(|r| match &r.1 {
                            Cmd::Open(path) => Some(path.clone()),
                            _ => None,
                        })
                    } else {
                        None
                    };
                    p.rows.clear();
                    p.recent.clear();
                    p.index = 0;
                    let more = hits.len() > 200;
                    if offset > 0 {
                        p.rows
                            .push(("← Предыдущие результаты".into(), Cmd::Page(offset - 200)));
                        p.index = usize::from(!hits.is_empty());
                    }
                    for hit in hits.into_iter().take(200) {
                        let path = hit.path;
                        let (dir, name) = path.rsplit_once('/').unwrap_or(("", &path));
                        let title = name.strip_suffix(".md").unwrap_or(name);
                        let mut details = vec![];
                        if let Some(alias) = hit.alias {
                            details.push(format!("Псевдоним · {alias}"));
                        }
                        if hit.recent && p.query.trim().is_empty() {
                            p.recent.insert(path.clone());
                            details.push("Недавнее".into());
                        }
                        if !dir.is_empty() {
                            details.push(dir.to_owned());
                        }
                        p.rows.push((
                            format!("{title}   {}", details.join("  ·  ")),
                            Cmd::Open(path),
                        ));
                    }
                    if more {
                        p.rows
                            .push(("Следующие результаты →".into(), Cmd::Page(offset + 200)))
                    }
                    if let Some(path) = previous
                        && let Some(i) = p
                            .rows
                            .iter()
                            .position(|r| matches!(&r.1,Cmd::Open(p) if *p==path))
                    {
                        p.index = i;
                        p.scroll.scroll_to_item(i);
                    }
                    p.pending = false;
                    cx.notify()
                });
            }
            task.await;
        })
        .detach()
    }
    pub(super) fn forget_documents(&mut self, path: Option<&str>, cx: &mut Context<Self>) {
        let mut next = self.layouts.clone();
        next.recent = self
            .recent_documents
            .iter()
            .filter(|p| path.is_some_and(|s| s != *p))
            .cloned()
            .collect();
        match self.commit_layouts(next) {
            Ok(()) => {
                self.recent_documents.clone_from(&self.layouts.recent);
                self.status = "Список недавних документов обновлён".into();
                if let Some(p) = &self.picker
                    && matches!(p.mode, Mode::Quick)
                {
                    self.filter_picker(p.query.clone(), 0, cx);
                }
            }
            Err(e) => {
                if let Some(p) = &mut self.picker {
                    p.error = e.clone();
                }
                self.status = e;
            }
        }
        cx.notify();
    }
    pub(super) fn visit_document(&mut self, path: &str) {
        self.recent_documents.retain(|p| p != path);
        self.recent_documents.insert(0, path.to_owned());
        self.recent_documents.truncate(50);
    }
    pub(super) fn dismiss_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.picker.take() {
            if let Some(focus) = &p.previous {
                focus.focus(w, cx)
            } else {
                self.focus_document(w, cx)
            }
            cx.notify()
        }
    }
    fn choose(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.picker else { return };
        if p.pending
            || p.input.read(cx).is_composing()
            || p.input.read(cx).value().as_ref() != p.query
        {
            return;
        }
        let Some((_, cmd)) = p.rows.get(i).cloned() else {
            return;
        };
        if let Cmd::Page(offset) = cmd {
            self.filter_picker(p.query.clone(), offset, cx);
            return;
        }
        if matches!(p.mode, Mode::Compose(_)) {
            if let Cmd::Open(path) = cmd {
                self.prepare_composition(path, vault::PlacementMode::Append, cx)
            }
            return;
        }
        if matches!(p.mode, Mode::Palette | Mode::Slash(_)) {
            if !self.enabled(&cmd) || matches!(&p.mode, Mode::Slash(t) if !self.slash_valid(t,cx)) {
                self.picker.as_mut().unwrap().error =
                    "Команда недоступна или текст изменился. Нажмите Esc".into();
                cx.notify();
                return;
            }
            self.remember_command(&cmd);
        }
        self.dismiss_picker(w, cx);
        self.action(cmd, w, cx)
    }
    fn create_from_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        if p.input.read(cx).is_composing() {
            return;
        }
        let mut path = p.input.read(cx).value().trim().replace('\\', "/");
        if matches!(p.mode, Mode::Base { .. }) {
            if let Err(e) = self.finish_base_picker(path, w, cx)
                && let Some(p) = &mut self.picker
            {
                p.error = e;
                cx.notify();
            }
            return;
        }
        let canvas = matches!(p.mode, Mode::NewCanvas);
        let folder = matches!(p.mode, Mode::NewFolder);
        let result = if path.is_empty() || path.ends_with('/') {
            Err("Введите название".into())
        } else if canvas {
            if !path.to_ascii_lowercase().ends_with(".canvas") {
                path.push_str(".canvas")
            }
            if self.workspace.canvas {
                Arc::make_mut(&mut self.v).create_canvas(&path)
            } else {
                Err("Canvas выключен".into())
            }
        } else if folder {
            Arc::make_mut(&mut self.v).create_folder(&path)
        } else {
            if !path.to_ascii_lowercase().ends_with(".md") {
                path.push_str(".md")
            }
            Arc::make_mut(&mut self.v).create(&path, "")
        };
        if let Err(e) = result {
            p.error = e;
            cx.notify();
            return;
        }
        self.dismiss_picker(w, cx);
        for (i, _) in path.match_indices('/') {
            self.collapsed.remove(&path[..=i]);
        }
        self.offset = 0;
        if folder {
            self.status = format!("Папка создана · {path}");
            // Keep an active search and its results when creating a folder
            // from the command palette.
            if self.workspace.files_enabled {
                self.left = true;
                self.bookmarks = false;
            }
        } else if canvas {
            self.action(Cmd::Open(path), w, cx)
        } else {
            self.edit_note(path, w, cx)
        }
        self.refresh(cx)
    }
    pub(super) fn picker_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.slash_special_key(e, w, cx) {
            return;
        }
        let p = self.picker.as_mut().unwrap();
        if p.input.read(cx).is_composing()
            || matches!(&p.mode,Mode::Property(edit) if edit.extra.as_ref().is_some_and(|q|q.read(cx).is_composing()))
        {
            return;
        }
        let key = e.keystroke.key.as_str();
        match key {
            "escape" => self.dismiss_picker(w, cx),
            "enter" if matches!(p.mode, Mode::Web) => {
                if !e.is_held {
                    match vault::web::address(&p.input.read(cx).value()) {
                        Ok(url) => {
                            self.dismiss_picker(w, cx);
                            self.open_web(&url, w, cx)
                        }
                        Err(e) => {
                            p.error = e;
                            cx.notify()
                        }
                    }
                }
            }
            "enter" if matches!(p.mode, Mode::Compose(_)) => {
                if !e.is_held {
                    if p.review.is_some() {
                        self.confirm_composition(w, cx)
                    } else if e.keystroke.modifiers.control || e.keystroke.modifiers.platform {
                        let path = p.input.read(cx).value().trim().replace('\\', "/");
                        self.prepare_composition(path, vault::PlacementMode::New, cx)
                    } else if !p.pending && p.input.read(cx).value().as_ref() == p.query {
                        let i = p.index;
                        if let Some((_, Cmd::Open(path))) = p.rows.get(i)
                            && e.keystroke.modifiers.shift
                        {
                            let target = path.clone();
                            self.prepare_composition(target, vault::PlacementMode::Prepend, cx)
                        } else {
                            self.choose(i, w, cx)
                        }
                    }
                }
            }
            "enter" if matches!(p.mode, Mode::Property(_)) => {
                if !e.is_held {
                    self.apply_property(w, cx)
                }
            }
            "enter"
                if matches!(
                    p.mode,
                    Mode::NewFolder | Mode::NewCanvas | Mode::Base { .. }
                ) || (matches!(p.mode, Mode::Quick) && e.keystroke.modifiers.shift) =>
            {
                if !e.is_held {
                    self.create_from_picker(w, cx)
                }
            }
            "up" | "down" if !p.rows.is_empty() => {
                let n = p.rows.len();
                p.index = (p.index + if key == "up" { n - 1 } else { 1 }) % n;
                p.scroll.scroll_to_item(p.index);
                cx.notify()
            }
            "enter" => {
                let i = p.index;
                if !e.is_held {
                    if matches!(p.mode, Mode::Quick)
                        && (e.keystroke.modifiers.control || e.keystroke.modifiers.platform)
                        && !p.pending
                        && p.input.read(cx).value().as_ref() == p.query
                        && let Some((_, Cmd::Open(path))) = p.rows.get(i)
                        && self
                            .tabs
                            .iter()
                            .any(|t| t.n.path == *path && t.popout.is_none())
                        && self
                            .split
                            .as_ref()
                            .is_none_or(|pane| pane.state.current.contains(path))
                    {
                        let target = path.clone();
                        self.dismiss_picker(w, cx);
                        self.open_beside(target, w, cx);
                    } else {
                        self.choose(i, w, cx)
                    }
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        w.prevent_default()
    }
    pub(super) fn picker_view(&self, p: &Picker, cx: &Context<Self>) -> impl IntoElement {
        let selected = self.selected();
        let accent = self.accent();
        let mut list = div()
            .id("picker-list")
            .min_h_0()
            .max_h(px(350.))
            .overflow_y_scroll()
            .track_scroll(&p.scroll);
        for (i, (label, cmd)) in p.rows.iter().enumerate() {
            let expected = if let Cmd::Open(path) = cmd {
                Some(path.clone())
            } else {
                None
            };
            let quick = matches!(p.mode, Mode::Quick);
            let recent = quick
                && p.query.trim().is_empty()
                && expected.as_ref().is_some_and(|v| p.recent.contains(v));
            let icon = if recent {
                Icon::Clock
            } else if let Some(path) = &expected {
                if self.v.is_board(path) {
                    Icon::Canvas
                } else if self.v.is_base(path) {
                    Icon::Table
                } else {
                    Icon::File
                }
            } else {
                Icon::File
            };
            let remove = expected.clone();
            let (title, details) = label.split_once("   ").unwrap_or((label, ""));
            list = list.child(
                div()
                    .id(("choice", i))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(i == p.index, |d| d.bg(selected))
                    .hover(move |d| d.bg(selected))
                    .when(quick && expected.is_some(), |d| {
                        d.child(self.glyph(icon, 16.))
                    })
                    .child(div().flex_1().min_w_0().truncate().child(title.to_owned()))
                    .child(
                        div()
                            .max_w(relative(0.52))
                            .truncate()
                            .text_xs()
                            .text_color(accent)
                            .child(details.to_owned()),
                    )
                    .when(recent, |d| {
                        d.child(
                            div()
                                .id(("forget-document", i))
                                .size(px(21.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .hover(|d| d.bg(rgba(0x98989a44)))
                                .child(self.glyph(Icon::Close, 13.))
                                .tooltip(|w, cx| {
                                    gpui_component::tooltip::Tooltip::new("Убрать из недавних")
                                        .build(w, cx)
                                })
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    cx.stop_propagation();
                                    s.forget_documents(remove.as_deref(), cx)
                                })),
                        )
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if let Some(path) = &expected {
                            let Some(i) = s.picker.as_ref().and_then(|p| {
                                p.rows.iter().position(
                                    |(_, cmd)| matches!(cmd,Cmd::Open(actual) if actual==path),
                                )
                            }) else {
                                return;
                            };
                            s.choose(i, w, cx)
                        } else {
                            s.choose(i, w, cx)
                        }
                    })),
            );
        }
        if p.rows.is_empty()
            && !matches!(
                p.mode,
                Mode::Web
                    | Mode::Base { .. }
                    | Mode::NewCanvas
                    | Mode::NewFolder
                    | Mode::Property(_)
            )
        {
            list = list.child(div().p_3().child(if p.pending {
                "Поиск…"
            } else {
                "Ничего не найдено"
            }))
        }
        if let Mode::Compose(r) = &p.mode {
            if let Some(plan) = &p.review {
                list = self.composition_review(plan, cx)
            } else {
                list = list.child(
                    div()
                        .id("new-composition")
                        .cursor_pointer()
                        .p_2()
                        .text_color(accent)
                        .child(format!("＋ Создать новую заметку · {}", p.query))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if let Some(p) = &s.picker {
                                let path = p.input.read(cx).value().trim().replace('\\', "/");
                                s.prepare_composition(path, vault::PlacementMode::New, cx)
                            }
                        })),
                );
            }
            list = list.child(
                div()
                    .text_xs()
                    .text_color(accent)
                    .p_2()
                    .child(format!("Из · {}", r.from)),
            );
        }
        if let Mode::Slash(target) = &p.mode {
            let popup = div()
                .id("slash-picker")
                .occlude()
                .flex()
                .flex_col()
                .gap_1()
                .w(px(388.))
                .max_h(px(320.))
                .bg(self.panel())
                .border_1()
                .border_color(selected)
                .shadow_lg()
                .rounded_lg()
                .p_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_1()
                        .child(div().text_lg().text_color(accent).child("/"))
                        .child(div().min_w_0().flex_1().child(Input::new(&p.input))),
                )
                .when(!p.error.is_empty(), |d| {
                    d.child(div().text_color(rgb(0xdf647b)).child(p.error.clone()))
                })
                .child(list)
                .child(
                    div()
                        .text_xs()
                        .text_color(accent)
                        .p_1()
                        .child("Enter  Выполнить    Пробел  Вставить текст    Esc  Отмена"),
                );
            return div()
                .absolute()
                .inset_0()
                .child(div().absolute().inset_0().occlude().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, w, cx| {
                        cx.stop_propagation();
                        s.dismiss_picker(w, cx)
                    }),
                ))
                .child(
                    anchored()
                        .position(target.anchor + point(px(0.), px(3.)))
                        .snap_to_window_with_margin(px(6.))
                        .child(popup),
                );
        }
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(65.))
            .pb_4()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x08071066))
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|s, _, w, cx| {
                            cx.stop_propagation();
                            s.dismiss_picker(w, cx)
                        }),
                    ),
            )
            .child(
                div()
                    .id("picker")
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .w(px(620.))
                    .max_w(relative(0.93))
                    .max_h_full()
                    .bg(self.panel())
                    .border_1()
                    .border_color(selected)
                    .shadow_lg()
                    .rounded_lg()
                    .p_3()
                    .child(div().flex().items_center().justify_between().child(div().text_xs().text_color(accent).child(match &p.mode {
                        Mode::Property(edit)=>edit.heading.as_str(),
                            Mode::Web=>"ОТКРЫТЬ ВЕБ-СТРАНИЦУ",
                            Mode::Base{target:Some(_),..}=>"ВСТАВИТЬ НОВУЮ БАЗУ",
                            Mode::Base{..}=>"СОЗДАТЬ БАЗУ",
                            Mode::NewCanvas=>"СОЗДАТЬ ХОЛСТ",
                            Mode::NewFolder=>"СОЗДАТЬ ПАПКУ",
                            Mode::Compose(_) if p.review.is_some()=>"ПРОВЕРКА ИЗМЕНЕНИЙ",
                            Mode::Compose(r) if r.selection.is_some()=>"ИЗВЛЕЧЬ ВЫДЕЛЕНИЕ",
                            Mode::Compose(_)=>"ОБЪЕДИНИТЬ ЗАМЕТКИ",
                            Mode::Quick => "БЫСТРЫЙ ПЕРЕХОД",
                            Mode::Links { .. } => "НЕСКОЛЬКО ЗАМЕТОК С ЭТИМ ИМЕНЕМ",
                        Mode::Palette | Mode::Slash(_) => "ПАЛИТРА КОМАНД",
                        Mode::Templates { .. } => "ВСТАВИТЬ ШАБЛОН",
                    }.to_owned())).when(matches!(p.mode,Mode::Quick) && !self.recent_documents.is_empty(),|d|d.child(
                        div().id("clear-recent-documents").cursor_pointer().text_xs().text_color(accent).rounded_md().px_2().py_1()
                        .hover(move|d|d.bg(selected)).child("Очистить недавние")
                        .on_click(cx.listener(|s,_,_,cx|s.forget_documents(None,cx))))))
                    .when(!matches!(&p.mode,Mode::Property(edit) if edit.confirm),|d|d.child(Input::new(&p.input)))
                    .when_some(if let Mode::Property(edit)=&p.mode{Some(edit)}else{None},|d,edit| d.child(self.property_form(edit,&p.query,cx)))
                    .when(!p.error.is_empty(),|d|d.child(div().text_color(rgb(0xdf647b)).child(p.error.clone())))
                    .when(matches!(p.mode,Mode::NewFolder|Mode::NewCanvas|Mode::Base{..}),|d|d.child(div().id("create-folder").p_2().bg(selected).rounded_md().cursor_pointer()
                        .child(if matches!(p.mode,Mode::Base{target:Some(_),..}){"Создать и вставить"}else if matches!(p.mode,Mode::Base{..}){"Создать базу"}else if matches!(p.mode,Mode::NewCanvas){"Создать холст"}else{"Создать папку"}).on_click(cx.listener(|s,_,w,cx|s.create_from_picker(w,cx)))))
                    .child(list)
                    .child(
                        div()
                            .text_xs()
                            .text_color(accent)
                            .pt_2()
                            .border_t_1()
                            .border_color(selected)
                            .child(match &p.mode{
                                Mode::Property(edit) if edit.confirm=>"Esc  Отмена",
                                Mode::Property(_)=>"Enter  Применить      Esc  Отмена",
                                Mode::Web=>"Enter  Открыть в новой вкладке      Esc  Отмена",
                                Mode::NewFolder|Mode::NewCanvas|Mode::Base{..}=>"Enter  Создать      Esc  Отмена",
                                Mode::Compose(_) if p.review.is_some()=>"Enter  Подтвердить      Esc  Отмена",
                                Mode::Compose(_)=>"Enter  В конец    Shift+Enter  В начало    Ctrl+Enter  Новый файл    Esc  Отмена",
                                Mode::Quick=>"Enter  Открыть    Ctrl+Enter  Новая вкладка    Shift+Enter  Создать заметку    Esc  Закрыть",
                                Mode::Templates{..}=>"↑ ↓  Выбор      Enter  Вставить      Esc  Отмена",
                                Mode::Links{..}=>"↑ ↓  Выбор      Enter  Открыть      Esc  Отмена",
                                Mode::Palette | Mode::Slash(_)=>"↑ ↓  Выбор      Enter  Выполнить      Esc  Закрыть",
                            }),
                    ),
            )
    }
}
