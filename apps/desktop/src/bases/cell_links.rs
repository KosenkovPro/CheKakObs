use super::*;
use crate::search_panel::{SearchOpen, SearchPlace};
use vault::bases::{CellLink, Row};

type Location = Option<(Host, usize)>;
type Position = (usize, usize, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Page {
    pub(super) position: Position,
    opening: SearchOpen,
    cursor: usize,
}

pub(super) struct Keys {
    focus: FocusHandle,
    previous: Option<FocusHandle>,
}

impl Page {
    fn at(self, row: usize, column: usize) -> bool {
        (self.position.0, self.position.1) == (row, column)
    }

    fn offset(self, start: usize) -> Self {
        Self {
            position: (self.position.0, self.position.1, start),
            cursor: start,
            ..self
        }
    }

    fn navigate(self, key: &str, shift: bool, count: usize) -> Option<Self> {
        let last = count.checked_sub(1)?;
        let cursor = match key {
            "home" => 0,
            "end" => last,
            "up" | "left" => self.cursor.saturating_sub(1),
            "down" | "right" => self.cursor.saturating_add(1),
            "tab" if shift => self.cursor.checked_sub(1).unwrap_or(last),
            "tab" => self.cursor.saturating_add(1) % count,
            "pageup" => self.cursor.saturating_sub(STEP),
            "pagedown" => self.cursor.saturating_add(STEP),
            _ => return None,
        }
        .min(last);
        Some(Self {
            cursor,
            ..self.offset(cursor / STEP * STEP)
        })
    }

    fn name(self) -> &'static str {
        match self.opening {
            SearchOpen::Current => "default",
            SearchOpen::Duplicate => "tab",
            SearchOpen::Place(SearchPlace::Split { down: false }) => "right",
            SearchOpen::Place(SearchPlace::Split { down: true }) => "down",
            SearchOpen::WINDOW => "window",
        }
    }

    fn label(self, lang: vault::UiLanguage) -> &'static str {
        match self.opening {
            SearchOpen::Current => lang.text("Здесь", "Here"),
            SearchOpen::Duplicate => lang.text("Новая вкладка", "New tab"),
            SearchOpen::Place(SearchPlace::Split { down: false }) => lang.text("Справа", "Right"),
            SearchOpen::Place(SearchPlace::Split { down: true }) => lang.text("Снизу", "Below"),
            SearchOpen::WINDOW => lang.text("Новое окно", "New window"),
        }
    }

    fn follow(self, modifiers: gpui::Modifiers) -> SearchOpen {
        match SearchOpen::from_modifiers(modifiers) {
            SearchOpen::Current => self.opening,
            explicit => explicit,
        }
    }
}

fn placement_tip(lang: vault::UiLanguage, tab: bool, split: bool) -> String {
    let key = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };
    let mut hints = vec![];
    if tab {
        hints.push(format!("{key} · {}", lang.text("Новая вкладка", "New tab")));
    }
    if split {
        hints.push(format!("{key}+Alt · {}", lang.text("Справа", "Right")));
        hints.push(format!("{key}+Alt+Shift · {}", lang.text("Снизу", "Below")));
    }
    hints.push(format!(
        "{key}+Shift · {}",
        lang.text("Новое окно", "New window")
    ));
    hints.join(
        "
",
    )
}

impl Desk {
    // The path is index-resolved. Reinterpreting it as a relative Markdown
    // link could select a namesake or split a literal '#' in a Canvas path.
    pub(crate) fn open_local_fragment(
        &mut self,
        path: String,
        part: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use vault::LocalMedia;
        if self.v.is_base(&path) {
            self.show_base_link(path, &part, w, cx);
            return;
        }
        let result = match self.v.local_media(&path) {
            Some(LocalMedia::Pdf) => vault::PdfTarget::new(path)
                .fragment(&part)
                .map(|target| self.open_pdf(target, w, cx)),
            Some(LocalMedia::Audio) => vault::MediaTime::parse(&part)
                .and_then(|time| self.play_audio(Ok(path), time, None, w, cx)),
            Some(LocalMedia::Video) => {
                vault::MediaTime::parse(&part).map(|time| self.open_video(path, time, w, cx))
            }
            Some(LocalMedia::Picture) => {
                self.action(Cmd::Open(path), w, cx);
                Ok(())
            }
            None if self.v.is_board(&path) => {
                self.action(Cmd::Open(path), w, cx);
                Ok(())
            }
            None => Err(format!("Файл не найден · {path}")),
        };
        if let Err(message) = result {
            self.status = message;
        }
        cx.notify();
    }

    pub(crate) fn launch_viewer_link(
        &mut self,
        url: &str,
        agent: bool,
        opening: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mcp_dialog_open() || self.jump_busy(cx) || cx.has_active_drag() {
            return;
        }
        if agent || opening != SearchOpen::Current {
            if let Err(message) = self.open_internal_web(url, opening, w, cx) {
                self.status = message.into();
                cx.notify();
                return;
            }
        } else {
            self.open_web(url, w, cx);
        }
        if opening != SearchOpen::WINDOW {
            w.activate_window();
        }
    }

    pub(crate) fn open_base_web(
        &mut self,
        at: Location,
        url: String,
        agent: bool,
        opening: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((Host::Window(id), _)) = at {
            self.open_window_target(id, url, WindowAction::BaseWeb { agent, opening }, w, cx);
        } else if let Some(host) = &self.file_host {
            host.with_owner(
                move |d, main, cx| d.launch_viewer_link(&url, agent, opening, main, cx),
                cx,
            );
        } else {
            self.launch_viewer_link(&url, agent, opening, w, cx);
        }
    }

    fn open_base_link(
        &mut self,
        at: Location,
        id: &std::sync::Weak<()>,
        pos: Position,
        opening: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (row, col, n) = pos;
        let Some(view) = self
            .panel_mut(at, id)
            .filter(|v| id.ptr_eq(&Arc::downgrade(&v.generation)))
        else {
            return false;
        };
        let Some(target) = view
            .visible_links(row, col)
            .and_then(|(_, links)| links.get(n))
        else {
            return false;
        };
        if !target.available {
            return false;
        }
        let path = target.path.clone();
        if target.web {
            self.open_base_web(at, path, false, opening, w, cx);
            return true;
        }
        let fragment = target.fragment.clone();
        self.place_base_target(at, path, fragment, opening, w, cx)
    }

    pub(crate) fn dispatch_base_target(
        &mut self,
        at: Location,
        path: String,
        fragment: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.place_base_target(at, path, fragment, SearchOpen::Current, w, cx)
    }

    pub(super) fn base_row_available(&self, path: &str) -> bool {
        self.v.contains_note(path)
            || (self.workspace.canvas && self.v.is_board(path))
            || (self.workspace.bases && self.v.is_base(path))
            || self.v.local_media(path).is_some()
    }

    pub(super) fn base_placement_tip(&self, path: &str) -> String {
        placement_tip(
            self.appearance.language,
            self.can_open_document_tab(path),
            self.can_split_document(path),
        )
    }

    pub(crate) fn place_base_target(
        &mut self,
        at: Location,
        path: String,
        fragment: String,
        opening: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let note = self.v.contains_note(&path);
        if !self.base_row_available(&path) {
            return false;
        }
        if opening != SearchOpen::Current {
            if let Some(host) = &self.file_host {
                let Some(owner) = host.owner_desk(cx) else {
                    return false;
                };
                if !owner.read(cx).allows_base_target(&path, opening) {
                    return false;
                }
                host.with_owner(
                    move |d, main, cx| {
                        if d.place_base_target(None, path, fragment, opening, main, cx) {
                            main.activate_window();
                        }
                    },
                    cx,
                );
                return true;
            }
            if !self.allows_base_target(&path, opening)
                || self.mcp_dialog_open()
                || self.jump_busy(cx)
            {
                return false;
            }
        }
        match at {
            Some((Host::Window(editor), _)) => {
                let action = if opening == SearchOpen::Current {
                    WindowAction::Computed(fragment)
                } else {
                    WindowAction::BasePlace(fragment, opening)
                };
                self.open_window_target(editor, path, action, w, cx);
                return true;
            }
            Some((Host::Pane(pane), _)) if !self.focus_base_host(pane, w, cx) => return false,
            _ => {}
        }
        if opening != SearchOpen::Current {
            if let Err(message) = self.open_base_result(path, fragment, opening, w, cx) {
                self.status = message;
                cx.notify();
                return false;
            }
            return true;
        }
        let command = if fragment.is_empty() {
            Cmd::Open(path)
        } else if note {
            Cmd::Follow(path, fragment)
        } else {
            Cmd::OpenFragment(path, fragment)
        };
        self.action(command, w, cx);
        true
    }

    fn allows_base_target(&self, path: &str, opening: SearchOpen) -> bool {
        match opening {
            SearchOpen::Current => true,
            SearchOpen::Duplicate => self.can_open_document_tab(path),
            SearchOpen::Place(SearchPlace::Split { .. }) => self.can_split_document(path),
            SearchOpen::WINDOW => self.base_row_available(path),
        }
    }

    fn open_base_result(
        &mut self,
        path: String,
        fragment: String,
        opening: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        if self.v.contains_note(&path) {
            match opening {
                SearchOpen::Duplicate => self.action(Cmd::FollowBeside(path, fragment), w, cx),
                SearchOpen::WINDOW => {
                    return self.note_window_at(
                        &path,
                        (!fragment.is_empty()).then_some(fragment),
                        w,
                        cx,
                    );
                }
                SearchOpen::Place(SearchPlace::Split { down }) => {
                    self.note_in_split(&path, down, w, cx)?;
                    if !fragment.is_empty()
                        && !self.follow_linked_fragment(&path, &fragment, false, w, cx)
                    {
                        return Err(self
                            .appearance
                            .language
                            .text(
                                "Не удалось открыть фрагмент заметки",
                                "Could not open note fragment",
                            )
                            .into());
                    }
                }
                SearchOpen::Current => unreachable!(),
            }
            return Ok(());
        }
        if opening == SearchOpen::Duplicate {
            return self.document_tab_at(path, &fragment, w, cx);
        }
        if let SearchOpen::Place(SearchPlace::Split { down }) = opening {
            if fragment.is_empty() {
                return self.quick_file_split(&path, down, w, cx);
            }
            let file = if self.v.is_base(&path) {
                vault::FileTarget::Base(path)
            } else if self.v.is_board(&path) {
                vault::FileTarget::Canvas(path)
            } else if self.v.indexed_page_source(&path) {
                return self.split_media_at(path, vault::MediaTime::parse(&fragment)?, down, w, cx);
            } else {
                vault::FileTarget::Pdf(vault::PdfTarget::new(path).fragment(&fragment)?)
            };
            return self.split_file_link(file, &fragment, down, w, cx);
        }
        if self.v.is_base(&path) {
            self.open_base_link_window(path, &fragment, w, cx)
        } else if self.v.local_media(&path) == Some(vault::LocalMedia::Video) {
            self.launch_video_at(&path, vault::MediaTime::parse(&fragment)?, true, w, cx)
        } else if self.v.local_media(&path) == Some(vault::LocalMedia::Audio) {
            let time = vault::MediaTime::has_fragment(&fragment)
                .then(|| vault::MediaTime::parse(&fragment))
                .transpose()?;
            self.launch_audio_at(path, time, w, cx)
        } else if !fragment.is_empty() && self.v.local_media(&path) == Some(vault::LocalMedia::Pdf)
        {
            let target = vault::PdfTarget::new(path).fragment(&fragment)?;
            self.follow_pdf(target, true, w, cx);
            Ok(())
        } else {
            self.open_quick_file(&path, true, w, cx)
        }
    }

    pub(super) fn empty_property_hint(&self, item: &Row, col: usize) -> Option<&'static str> {
        if !item.cells.get(col)?.is_empty() {
            return None;
        }
        let lang = self.appearance.language;
        Some(if item.property_present(col)? {
            lang.text(
                "Свойство есть, значение пустое",
                "Property exists and is empty",
            )
        } else {
            lang.text("Свойство отсутствует", "Property missing")
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn base_field(
        &self,
        field: Div,
        view: &View,
        at: Location,
        row: usize,
        col: usize,
        item: &Row,
        cx: &Context<Self>,
    ) -> AnyElement {
        let selectable = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
            .is_some_and(|t| t.presentation == Presentation::Table);
        let select = self.shift_selection(view, at, row, col);
        let Some(links) = item.link_cells.get(&col).filter(|v| !v.is_empty()) else {
            if selectable {
                return field
                    .id(("base-plain-cell", row * 65536 + col))
                    .when_some(self.empty_property_hint(item, col), |d, hint| {
                        d.aria_label(hint).tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                        })
                    })
                    .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                        if e.modifiers().shift
                            && SearchOpen::from_modifiers(e.modifiers()) == SearchOpen::Current
                        {
                            select(s, w, cx);
                        }
                    }))
                    .into_any_element();
            }
            return field.into_any_element();
        };
        let single = links.len() == 1;
        let disabled = single && !links[0].available;
        let web_count = links.iter().filter(|link| link.web).count();
        let lang = self.appearance.language;
        let hint = if disabled {
            format!(
                "{} · {}{}",
                lang.text("Цель недоступна", "Target unavailable"),
                links[0].path,
                links[0].fragment
            )
        } else if single {
            format!("{}{}", links[0].path, links[0].fragment)
        } else {
            format!(
                "{} · {}",
                lang.text("Показать ссылки", "Show links"),
                links.len()
            )
        };
        let hint = if single && links[0].web {
            format!(
                "{} · {hint}\n{}",
                lang.text("Открыть веб-страницу", "Open web page"),
                placement_tip(lang, true, true)
            )
        } else if !single {
            let web = if web_count > 0 {
                format!(" · ↗ {} {web_count}", lang.text("Веб-адресов", "Web links"))
            } else {
                String::new()
            };
            format!("{hint}{web}\n{}", placement_tip(lang, true, true))
        } else if !disabled && self.allows_base_target(&links[0].path, SearchOpen::WINDOW) {
            format!("{hint}\n{}", self.base_placement_tip(&links[0].path))
        } else {
            hint
        };
        let id = Arc::downgrade(&view.generation);
        let position = (view.sort, view.offset);
        field
            .id(("base-linked-cell", row * 65536 + col))
            .when(web_count > 0, |d| {
                d.relative()
                    .pr_6()
                    .child(div().absolute().right_1().top_0().text_sm().child("↗"))
            })
            .aria_label(hint.clone())
            .when(!disabled, |d| d.role(Role::Button))
            .when(disabled, |d| d.opacity(0.65))
            .when(!disabled, |d| {
                d.cursor_pointer()
                    .text_color(self.accent())
                    .hover(|d| d.underline())
            })
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx))
            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                cx.stop_propagation();
                let opening = SearchOpen::from_modifiers(e.modifiers());
                if selectable && e.modifiers().shift && opening == SearchOpen::Current {
                    select(s, w, cx);
                    return;
                }
                if disabled
                    || !s.panel_mut(at, &id).is_some_and(|v| {
                        (v.sort, v.offset) == position && v.visible_links(row, col).is_some()
                    })
                {
                    return;
                }
                if single {
                    if !s.open_base_link(at, &id, (row, col, 0), opening, w, cx) {
                        s.status = lang
                            .text(
                                "Не удалось открыть ссылку в выбранном месте",
                                "Could not open link at the selected location",
                            )
                            .into();
                        cx.notify();
                    }
                } else if let Some(view) = s.panel_mut(at, &id)
                    && id.ptr_eq(&Arc::downgrade(&view.generation))
                {
                    let close = view.link_page.is_some_and(|p| {
                        p.at(row, col) && (opening == SearchOpen::Current || opening == p.opening)
                    });
                    if close {
                        view.dismiss_links(w, cx);
                    } else {
                        view.show_cell_links(row, col, opening, w, cx);
                    }
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    fn cell_link_key(
        &mut self,
        at: Location,
        id: &std::sync::Weak<()>,
        page: Page,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.appearance.language;
        let Some(view) = self.panel_mut(at, id).filter(|v| {
            id.ptr_eq(&Arc::downgrade(&v.generation))
                && v.link_page == Some(page)
                && v.links_focused(w)
        }) else {
            return;
        };
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        if key != "enter" && (m.control || m.platform || m.alt) {
            return;
        }
        let (row, col, _) = page.position;
        let count = view
            .visible_links(row, col)
            .map_or(0, |(_, links)| links.len());
        let next = page.navigate(key, m.shift, count);
        if next.is_none() && !matches!(key, "enter" | "escape" | "space" | " ") {
            return;
        }
        cx.stop_propagation();
        w.prevent_default();
        if let Some(next) = next {
            view.link_page = Some(next);
        } else if e.is_held {
            return;
        } else if key != "enter" {
            view.dismiss_links(w, cx);
        } else {
            if view.checking || !view.mcp_idle() {
                return;
            }
            if !self.open_base_link(at, id, (row, col, page.cursor), page.follow(m), w, cx) {
                self.status = lang
                    .text(
                        "Ссылка или место открытия недоступны",
                        "Link or destination unavailable",
                    )
                    .into();
            }
        }
        cx.notify();
    }

    pub(super) fn base_link_panel(
        &self,
        view: &View,
        at: Location,
        page: Page,
        heading: &str,
        links: &[CellLink],
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let (row, col, start) = page.position;
        let count = links.len();
        let start = start.min(count.saturating_sub(1) / STEP * STEP);
        let end = (start + STEP).min(count);
        let mut bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(heading.to_owned()),
            )
            .when(view.link_keys.is_some(), |bar| {
                bar.child(div().text_xs().child(lang.text(
                    "↑↓ · Enter открыть · Esc назад",
                    "↑↓ · Enter open · Esc back",
                )))
            })
            .child(page.label(lang))
            .child(format!(
                "{}–{} {} {count}",
                start + 1,
                end,
                lang.text("из", "of")
            ));
        for (key, label, next) in [
            ("links-prev", "←", start.checked_sub(STEP)),
            ("links-next", "→", (end < count).then_some(end)),
            ("links-close", lang.text("Закрыть", "Close"), None),
        ] {
            if next.is_none() && key != "links-close" {
                continue;
            }
            let id = Arc::downgrade(&view.generation);
            bar = bar.child(
                div()
                    .id(key)
                    .role(Role::Button)
                    .aria_label(match key {
                        "links-prev" => lang.text("Предыдущие ссылки", "Previous links"),
                        "links-next" => lang.text("Следующие ссылки", "Next links"),
                        _ => label,
                    })
                    .cursor_pointer()
                    .px_1()
                    .text_color(self.accent())
                    .child(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if let Some(view) = s.panel_mut(at, &id)
                            && id.ptr_eq(&Arc::downgrade(&view.generation))
                            && view.link_page == Some(page)
                        {
                            if let Some(n) = next {
                                view.link_page = Some(page.offset(n));
                                if let Some(keys) = &view.link_keys {
                                    keys.focus.focus(w, cx);
                                }
                            } else {
                                view.dismiss_links(w, cx);
                            }
                            cx.notify();
                        }
                    })),
            );
        }
        let id = Arc::downgrade(&view.generation);
        let mut panel = div()
            .when_some(view.link_keys.as_ref(), |panel, keys| {
                panel.track_focus(&keys.focus).on_key_down(cx.listener(
                    move |desk, e: &KeyDownEvent, w, cx| {
                        desk.cell_link_key(at, &id, page, e, w, cx);
                    },
                ))
            })
            .flex()
            .flex_col()
            .text_sm()
            .bg(self.panel())
            .rounded_md()
            .p_2()
            .child(bar);
        for (index, link) in links.iter().enumerate().take(end).skip(start) {
            let address = format!("{}{}", link.path, link.fragment);
            let path = if link.fragment.is_empty() {
                address.clone()
            } else {
                format!("{}  ›  {}", link.path, link.fragment)
            };
            let title = if link.label.is_empty() || link.label == address {
                path.clone()
            } else if link.web || page.cursor == index {
                // A long alias must not push the host out of the visible line.
                format!("{path}  ·  {}", link.label)
            } else {
                format!("{}  ·  {path}", link.label)
            };
            let title = if link.web {
                format!("↗  {title}")
            } else {
                title
            };
            let path = if link.web {
                format!("{path}\n{}", placement_tip(lang, true, true))
            } else {
                format!("{path}\n{}", self.base_placement_tip(&link.path))
            };
            let title = if page.cursor == index {
                format!("▶  {title}")
            } else {
                title
            };
            if !link.available {
                panel = panel.child(div().opacity(0.65).truncate().child(format!(
                    "{} · {title}",
                    lang.text("Недоступно", "Unavailable")
                )));
                continue;
            }
            let id = Arc::downgrade(&view.generation);
            panel = panel.child(
                div()
                    .id(("base-link-path", index))
                    .role(Role::Button)
                    .aria_label(title.clone())
                    .cursor_pointer()
                    .text_color(self.accent())
                    .hover(|d| d.underline())
                    .truncate()
                    .child(title)
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                        cx.stop_propagation();
                        if s.panel_mut(at, &id)
                            .is_some_and(|v| v.link_page == Some(page))
                        {
                            let opening = page.follow(e.modifiers());
                            if !s.open_base_link(at, &id, (row, col, index), opening, w, cx) {
                                s.status = lang
                                    .text(
                                        "Не удалось открыть ссылку в выбранном месте",
                                        "Could not open link at the selected location",
                                    )
                                    .into();
                                cx.notify();
                            }
                        }
                    })),
            );
        }
        panel
    }
}

const STEP: usize = 3;

use serde_json::{Value, json};

pub(super) fn pane_type(a: &Value) -> Result<SearchOpen, &'static str> {
    match a.get("paneType").map(Value::as_str) {
        None | Some(Some("default")) => Ok(SearchOpen::Current),
        Some(Some("tab")) => Ok(SearchOpen::Duplicate),
        Some(Some("right")) => Ok(SearchOpen::split(false)),
        Some(Some("down")) => Ok(SearchOpen::split(true)),
        Some(Some("window")) => Ok(SearchOpen::WINDOW),
        _ => Err("Invalid Bases paneType"),
    }
}

pub(super) fn valid_fields(a: &Value, active: bool) -> bool {
    ["linkAction", "linkRow", "linkColumn"]
        .iter()
        .all(|k| a.get(*k).is_some() == active)
        && ["linkIndex", "linkPath", "linkFragment"]
            .iter()
            .all(|k| a.get(*k).is_some() == (active && a["linkAction"] == "follow"))
        && (a.get("reviewedWeb").is_none() || (active && a["linkAction"] == "follow"))
}

impl View {
    pub(super) fn links_focused(&self, w: &Window) -> bool {
        self.link_page.is_some()
            && self
                .link_keys
                .as_ref()
                .is_some_and(|keys| keys.focus.is_focused(w))
    }

    pub(super) fn show_cell_links(
        &mut self,
        row: usize,
        col: usize,
        opening: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        if !self.links_focused(w) {
            self.link_keys = Some(Keys {
                focus: cx.focus_handle(),
                previous: w.focused(cx),
            });
        }
        self.link_page = Some(Page {
            position: (row, col, 0),
            opening,
            cursor: 0,
        });
        if let Some(keys) = &self.link_keys {
            keys.focus.focus(w, cx);
        }
    }

    pub(super) fn dismiss_links(&mut self, w: &mut Window, cx: &mut Context<Desk>) {
        self.link_page = None;
        if let Some(keys) = self.link_keys.take()
            && keys.focus.is_focused(w)
            && let Some(previous) = keys.previous
        {
            previous.focus(w, cx);
        }
    }

    pub(super) fn visible_links(&self, row: usize, column: usize) -> Option<(&str, &[CellLink])> {
        if self.source || !(self.offset..self.offset + PAGE).contains(&row) {
            return None;
        }
        let table = self.data.as_ref()?.as_ref().ok()?.table.as_ref().ok()?;
        let item = table.rows.get(row)?;
        if self.folds.hidden(table, row) {
            return None;
        }
        Some((&item.path, item.link_cells.get(&column)?))
    }

    pub(super) fn link_panel(&self) -> Option<Value> {
        let page = self.link_page?;
        let (row, column, start) = page.position;
        let (path, links) = self.visible_links(row, column)?;
        Some(
            json!({"row":row,"rowPath":path,"column":column,"paneType":page.name(),"start":start,"cursor":page.cursor,"end":(start+STEP).min(links.len()),"total":links.len()}),
        )
    }
}

impl Desk {
    pub(super) fn mcp_cell_links(
        &mut self,
        at: Location,
        id: &std::sync::Weak<()>,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let view = self
            .panel_mut(at, id)
            .filter(|v| id.ptr_eq(&Arc::downgrade(&v.generation)) && !v.checking && v.mcp_idle())
            .ok_or("Base changed or busy")?;
        let number = |key: &str| {
            a[key]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("Expected zero-based link position")
        };
        let row = number("linkRow")?;
        let col = number("linkColumn")?;
        if !view.allows_cell_links(row, col) {
            return Err("Move the selection cursor to the link cell first");
        }
        let (_, links) = view
            .visible_links(row, col)
            .filter(|(path, _)| a["rowPath"] == *path)
            .ok_or("Check visible row, rowPath and link column")?;
        let current = view.link_page.filter(|p| p.at(row, col));
        let start = current.map(|p| p.position.2);
        let opening = if a["linkAction"] == "show" || a.get("paneType").is_some() {
            pane_type(a)?
        } else {
            current.map_or(SearchOpen::Current, |p| p.opening)
        };
        let page = match a["linkAction"].as_str() {
            Some("show") if !links.is_empty() => Some(Page {
                position: (row, col, 0),
                opening,
                cursor: 0,
            }),
            Some(key @ ("up" | "down" | "home" | "end")) if current.is_some() => {
                current.and_then(|p| p.navigate(key, false, links.len()))
            }
            Some("close") if start.is_some() => None,
            Some("next") if start.is_some_and(|i| i + STEP < links.len()) => {
                current.map(|p| p.offset(p.position.2 + STEP))
            }
            Some("previous") if start.is_some_and(|i| i >= STEP) => {
                current.map(|p| p.offset(p.position.2 - STEP))
            }
            Some("follow") => {
                let n = number("linkIndex")?;
                if links.len() > 1 && !start.is_some_and(|i| (i..i + STEP).contains(&n)) {
                    return Err("Show the corresponding link page first");
                }
                if !links.get(n).is_some_and(|l| {
                    l.available && a["linkPath"] == l.path && a["linkFragment"] == l.fragment
                }) {
                    return Err("Check available target, exact linkPath and linkFragment");
                }
                if links[n].web {
                    if a["reviewedWeb"] != true {
                        return Err("Review the exact web URL and use reviewedWeb=true");
                    }
                    let url = links[n].path.clone();
                    if self.file_host.is_none() && !matches!(at, Some((Host::Window(_), _))) {
                        return self.open_internal_web(&url, opening, w, cx);
                    }
                    self.open_base_web(at, url, true, opening, w, cx);
                    return Ok(json!({"dispatched":true,"pending":true}));
                }
                if a.get("reviewedWeb").is_some() {
                    return Err("reviewedWeb is only valid for a web link");
                }
                if !self.open_base_link(at, id, (row, col, n), opening, w, cx) {
                    return Err("Target or host unavailable");
                }
                return Ok(json!({"dispatched":true}));
            }
            _ => return Err("Check link action and current link panel"),
        };
        if page.is_none() {
            view.dismiss_links(w, cx);
        }
        view.link_page = page;
        cx.notify();
        Ok(json!({"dispatched":true,"linkPanel":view.link_panel()}))
    }
}

#[cfg(test)]
mod placement_tests {
    use super::*;

    #[test]
    fn cursor_tracks_cell_link_pages_without_changing_destination() {
        let start = Page {
            position: (7, 4, 0),
            cursor: 0,
            opening: SearchOpen::WINDOW,
        };
        assert_eq!(start.navigate("up", false, 5), Some(start));
        let end = start.navigate("tab", true, 5).unwrap();
        assert_eq!(end.cursor, 4);
        assert_eq!(end.position, (7, 4, 3));
        assert_eq!(end.opening, SearchOpen::WINDOW);
        assert_eq!(end.navigate("tab", false, 5), Some(start));
        assert_eq!(start.navigate("end", false, 5), Some(end));
        let next = start.navigate("pagedown", false, 5).unwrap();
        assert_eq!(next.cursor, 3);
        assert_eq!(next.navigate("up", false, 5).unwrap().position, (7, 4, 0));
        assert_eq!(end.navigate("pageup", false, 5).unwrap().cursor, 1);
        assert_eq!(end.navigate("home", false, 5), Some(start));
        assert!(start.navigate("down", false, 0).is_none());
    }

    #[test]
    fn bases_pane_types_match_result_gestures() {
        for platform in [false, true] {
            for (name, alt, shift, expected) in [
                ("tab", false, false, SearchOpen::Duplicate),
                ("right", true, false, SearchOpen::split(false)),
                ("down", true, true, SearchOpen::split(true)),
                ("window", false, true, SearchOpen::WINDOW),
            ] {
                let m = gpui::Modifiers {
                    control: !platform,
                    platform,
                    alt,
                    shift,
                    ..Default::default()
                };
                let page = Page {
                    position: (5, 2, 0),
                    cursor: 0,
                    opening: expected,
                }
                .offset(STEP);
                assert!(page.at(5, 2) && !page.at(5, 3));
                assert_eq!(page.position.2, STEP);
                assert_eq!(page.name(), name);
                assert_eq!(page.follow(gpui::Modifiers::default()), expected);
                assert_eq!(
                    page.follow(gpui::Modifiers {
                        control: true,
                        ..Default::default()
                    }),
                    SearchOpen::Duplicate
                );
                assert!(SearchOpen::from_modifiers(m) == expected);
                assert!(pane_type(&json!({"paneType": name})).unwrap() == expected);
            }
        }
        let shift = gpui::Modifiers {
            shift: true,
            ..Default::default()
        };
        assert!(SearchOpen::from_modifiers(shift) == SearchOpen::Current);
        assert!(pane_type(&json!({})).unwrap() == SearchOpen::Current);
        assert!(pane_type(&json!({"paneType":"default"})).unwrap() == SearchOpen::Current);
        assert!(pane_type(&json!({"paneType":"unknown"})).is_err());
        assert!(pane_type(&json!({"paneType":null})).is_err());
    }
}
