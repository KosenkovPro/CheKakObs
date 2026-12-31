use super::*;

use sidebar::Origin;

impl Picker {
    pub(super) fn select_row(&mut self, index: usize) {
        self.cancel_enter();
        self.index = index;
        self.remember_blank_choice();
        self.scroll.scroll_to_item(index);
    }

    pub(super) fn remember_blank_choice(&self) {
        let Some(slot) = &self.blank_slot else { return };
        let mut saved = slot.borrow_mut();
        if self.rows.is_empty() {
            saved.remember(0, 0, None);
        } else if let Some((_, Cmd::Open(path))) = self.rows.get(self.index) {
            // The main picker adds a previous-page row, which isn't a file.
            let absolute = self.offset + self.index - usize::from(self.offset > 0);
            let page = vault::QuickTab::PAGE;
            saved.remember(absolute / page * page, absolute % page, Some(path));
        }
    }

    pub(super) fn cancel_enter(&mut self) {
        self.enter = None;
        if Arc::weak_count(&self.intent) > 0 {
            self.intent = Arc::new(());
        }
    }

    pub(super) fn finish_enter(&mut self, cx: &mut Context<Desk>) {
        let Some(enter) = self.enter.take() else {
            return;
        };
        let Some((_, Cmd::Open(target))) = self.rows.get(self.index) else {
            return;
        };
        let target = target.clone();
        let stamp = Arc::downgrade(&self.intent);
        enter.dispatch(cx, move |d, input, (origin, separate), w, cx| {
            let Some(p) = &d.picker else { return };
            if p.input != *input
                || !stamp.ptr_eq(&Arc::downgrade(&p.intent))
                || !matches!(p.mode, Mode::Quick)
                || p.pending
                || !origin.current(d)
                || !d.workspace.quick_switcher
                || d.jump_busy(cx)
                || d.rename.is_some()
                || d.deleting.is_some()
                || !matches!(p.rows.get(p.index), Some((_, Cmd::Open(path))) if *path == target)
            {
                return;
            }
            d.choose_with_tab(p.index, separate, w, cx);
        });
    }
}
impl Desk {
    pub(super) fn quick_enter(
        &mut self,
        separate: QuickTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = &self.picker else { return };
        if !self.workspace.quick_switcher || !p.input.read(cx).focus_handle(cx).is_focused(w) {
            return;
        }
        let value = p.input.read(cx).value();
        if value.as_ref() != p.query {
            self.filter_picker(value.to_string(), 0, cx);
        } else if p
            .context
            .as_ref()
            .is_none_or(|snapshot| !snapshot.current(self))
        {
            // Do not redirect a selection from the previous recent-file order.
            self.sync_quick_picker(cx);
            return;
        }
        let origin = Origin::capture(self);
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        if p.pending {
            p.enter = Some(sidebar::Enter::new(&p.input, (origin, separate), w, cx));
        } else {
            let i = p.index;
            self.choose_with_tab(i, separate, w, cx);
        }
    }

    pub(super) fn quick_page(&mut self, next: bool, whole: bool, cx: &mut Context<Self>) {
        let Some(p) = self.picker.as_mut() else {
            return;
        };
        if p.pending || p.rows.is_empty() || p.input.read(cx).value().as_ref() != p.query {
            return;
        }
        if whole {
            let offset = p.rows.iter().find_map(|(_, cmd)| match cmd {
                Cmd::Page(to) if (next && *to > p.offset) || (!next && *to < p.offset) => Some(*to),
                _ => None,
            });
            if let Some(offset) = offset {
                let query = p.query.clone();
                self.filter_picker(query, offset, cx);
            }
        } else {
            p.select_row(p.picker_viewport().page(next));
            cx.notify();
        }
    }
}

impl Desk {
    /// Only the saved YAML prefix is copied on the UI thread. The worker
    /// reads the edited prefix from a persistent snapshot without IME preedit.
    pub(crate) fn quick_snapshot(
        &self,
        query: &str,
        cx: &App,
    ) -> impl FnOnce() -> vault::quick::Index + Send + 'static {
        let index = self
            .quick_index
            .watching(self.quick_alias_epoch.clone())
            .with_other_files(self.workspace.show_other_files);
        let mut drafts = Vec::new();
        if vault::quick::SwitcherQuery::parse(query).uses_aliases() {
            for tab in &self.tabs {
                if tab.opening {
                    continue;
                }
                let rope = tab.e.read(cx).committed_text();
                let saved = &tab.n.text;
                if !saved.starts_with("---") && !rope.chars().take(3).eq("---".chars()) {
                    continue;
                }
                let prefix = vault::quick::alias_prefix(saved.chars());
                drafts.push((tab.n.path.clone(), prefix, rope.clone()));
            }
        }
        move || {
            index.with_drafts(drafts.into_iter().map(|(path, saved, rope)| {
                let edited = vault::quick::alias_prefix(rope.chars());
                (path, saved, edited)
            }))
        }
    }
}

pub(crate) fn scope_bar(
    d: &Desk,
    query: &str,
    path: Option<&str>,
    focus: &FocusHandle,
    apply: impl Fn(String, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let lang = d.appearance.language;
    let selected = d.selected();
    let accent = d.accent();
    let choices = scope_choices(d, query, path);
    let mut bar = div()
        .track_focus(focus)
        .flex()
        .flex_wrap()
        .gap_1()
        .text_xs();
    for (i, (label, active, next)) in choices.into_iter().enumerate() {
        let apply = apply.clone();
        let hint = if active {
            format!("{} · {label}", lang.text("Снять фильтр", "Remove filter"))
        } else {
            label.clone()
        };
        bar = bar.child(
            div()
                .id(("quick-filter", i))
                .tab_index(0)
                .focus_visible(|el| el.underline())
                .role(Role::Button)
                .aria_label(hint.clone())
                .max_w(px(245.))
                .truncate()
                .px_2()
                .py_1()
                .rounded_sm()
                .cursor_pointer()
                .when(active, |d| d.bg(selected).text_color(accent))
                .hover(move |d| d.bg(selected))
                .child(label)
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx)
                })
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(move |_, w, cx| apply(next.clone(), w, cx)),
        );
    }
    bar
}

pub(super) fn scope_choices(
    d: &Desk,
    query: &str,
    path: Option<&str>,
) -> Vec<(String, bool, String)> {
    let lang = d.appearance.language;
    let scope = vault::quick::SwitcherQuery::parse(query);
    let mut choices = Vec::new();
    for (kind, ru, en, available) in [
        ("note", "Заметки", "Notes", true),
        ("canvas", "Холсты", "Canvas", d.workspace.canvas),
        ("base", "Базы", "Bases", d.workspace.bases),
        ("pdf", "PDF", "PDF", d.workspace.quick_attachments),
        (
            "image",
            "Изображения",
            "Images",
            d.workspace.quick_attachments,
        ),
        ("audio", "Аудио", "Audio", d.workspace.quick_attachments),
        ("video", "Видео", "Video", d.workspace.quick_attachments),
        (
            "file",
            "Другие файлы",
            "Other files",
            d.workspace.quick_attachments && d.workspace.show_other_files,
        ),
    ] {
        let active = scope.types.contains(kind);
        if !active && !available {
            continue;
        }
        let mut next = scope.clone();
        if active {
            next.types.remove(kind);
        } else {
            next.types.insert(kind);
        }
        choices.push((lang.text(ru, en).to_owned(), active, next.render()));
    }
    for ext in &scope.extensions {
        let mut next = scope.clone();
        next.extensions.remove(ext);
        let label = if ext.is_empty() {
            lang.text("Без расширения", "No extension").to_owned()
        } else {
            format!(".{ext}")
        };
        choices.push((format!("{label} ×"), true, next.render()));
    }
    if let Some(path) = path
        && let Some(next) = scope.extension_query(path)
        && next != scope.render()
    {
        let suffix = path
            .rsplit('/')
            .next()
            .and_then(|name| name.rsplit_once('.'))
            .map_or("", |(_, ext)| ext);
        let label = if suffix.is_empty() {
            lang.text("Без расширения", "No extension").to_owned()
        } else {
            format!("{} .{suffix}", lang.text("Только", "Only"))
        };
        choices.push((label, false, next));
    }
    if let Some(folder) = &scope.folder {
        let mut next = scope.clone();
        next.folder = None;
        if let Some((parent, _)) = folder.rsplit_once('/')
            && let Some(query) = scope.with_folder(parent)
        {
            choices.push((format!("↑ /{parent}"), false, query));
        }
        choices.push((
            format!("{} /{folder} ×", lang.text("Папка", "Folder")),
            true,
            next.render(),
        ));
    }
    if let Some(path) = path
        && let Some(next) = scope.folder_query(path)
        && next != scope.render()
    {
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        choices.push((
            format!("{} /{dir}", lang.text("Только в", "Only in")),
            false,
            next,
        ));
    }
    if scope.filtered() {
        choices.push((lang.text("Сбросить", "Reset").to_owned(), false, scope.text));
    }
    choices.retain(|(_, _, query)| {
        query.chars().count() <= 4096 && !query.chars().any(char::is_control)
    });
    choices
}
