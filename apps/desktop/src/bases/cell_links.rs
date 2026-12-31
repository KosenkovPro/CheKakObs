use super::*;
use crate::search_panel::{SearchOpen, SearchPlace};
use vault::bases::{CellLink, Row};

type Location = Option<(Host, usize)>;
type Position = (usize, usize, usize);

pub(super) fn placement_tip(lang: vault::UiLanguage, note: bool) -> String {
    let key = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };
    let mut hints = vec![];
    if note {
        hints.push(format!("{key} · {}", lang.text("Новая вкладка", "New tab")));
    }
    hints.push(format!("{key}+Alt · {}", lang.text("Справа", "Right")));
    hints.push(format!("{key}+Alt+Shift · {}", lang.text("Снизу", "Below")));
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

    pub(crate) fn launch_base_web(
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
        if agent || matches!(opening, SearchOpen::Place(_)) {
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
                move |d, main, cx| d.launch_base_web(&url, agent, opening, main, cx),
                cx,
            );
        } else {
            self.launch_base_web(&url, agent, opening, w, cx);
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
        if !(note
            || self.v.is_board(&path)
            || self.v.is_base(&path)
            || self.v.local_media(&path).is_some())
        {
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
            SearchOpen::Duplicate => self.v.contains_note(path),
            SearchOpen::Place(SearchPlace::Split { .. }) => self.can_split_document(path),
            SearchOpen::WINDOW => {
                self.v.contains_note(path)
                    || (self.workspace.canvas && self.v.is_board(path))
                    || (self.workspace.bases && self.v.is_base(path))
                    || self.v.local_media(path) == Some(vault::LocalMedia::Pdf)
            }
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
        if let SearchOpen::Place(SearchPlace::Split { down }) = opening {
            if fragment.is_empty() {
                return self.quick_file_split(&path, down, w, cx);
            }
            let file = if self.v.is_base(&path) {
                vault::FileTarget::Base(path)
            } else if self.v.is_board(&path) {
                vault::FileTarget::Canvas(path)
            } else {
                vault::FileTarget::Pdf(vault::PdfTarget::new(path).fragment(&fragment)?)
            };
            return self.split_file_link(file, &fragment, down, w, cx);
        }
        if self.v.is_base(&path) {
            self.open_base_link_window(path, &fragment, w, cx)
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
                placement_tip(lang, true)
            )
        } else if single && !disabled && self.allows_base_target(&links[0].path, SearchOpen::WINDOW)
        {
            format!(
                "{hint}\n{}",
                placement_tip(lang, self.v.contains_note(&links[0].path))
            )
        } else {
            hint
        };
        let id = Arc::downgrade(&view.generation);
        let position = (view.sort, view.offset);
        field
            .id(("base-linked-cell", row * 64 + col))
            .when(single && links[0].web, |d| {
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
                    s.open_base_link(at, &id, (row, col, 0), opening, w, cx);
                } else if let Some(view) = s.panel_mut(at, &id)
                    && id.ptr_eq(&Arc::downgrade(&view.generation))
                {
                    let close = matches!(view.link_page,Some((r,c,_)) if r==row && c==col);
                    view.link_page = (!close).then_some((row, col, 0));
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    pub(super) fn base_link_panel(
        &self,
        view: &View,
        at: Location,
        pos: Position,
        heading: &str,
        links: &[CellLink],
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.appearance.language;
        let (row, col, start) = pos;
        let count = links.len();
        let start = start.min(count.saturating_sub(1) / STEP * STEP);
        let end = (start + STEP).min(count);
        let mut bar = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(heading.to_owned()),
            )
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
                    .on_click(cx.listener(move |s, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(view) = s.panel_mut(at, &id)
                            && id.ptr_eq(&Arc::downgrade(&view.generation))
                            && view.link_page == Some(pos)
                        {
                            view.link_page = next.map(|n| (row, col, n));
                            cx.notify();
                        }
                    })),
            );
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .text_sm()
            .bg(self.panel())
            .rounded_md()
            .p_2()
            .child(bar);
        for (index, link) in links.iter().enumerate().take(end).skip(start) {
            let path = format!("{}{}", link.path, link.fragment);
            let title = if link.label.is_empty() || link.label == path {
                path.clone()
            } else {
                format!("{}  ·  {path}", link.label)
            };
            let title = if link.web {
                format!("↗  {title}")
            } else {
                title
            };
            let path = if link.web {
                format!("{path}\n{}", placement_tip(lang, true))
            } else {
                path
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
                            .is_some_and(|v| v.link_page == Some(pos))
                        {
                            s.open_base_link(
                                at,
                                &id,
                                (row, col, index),
                                SearchOpen::from_modifiers(e.modifiers()),
                                w,
                                cx,
                            );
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
    fn visible_links(&self, row: usize, column: usize) -> Option<(&str, &[CellLink])> {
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
        let (row, column, start) = self.link_page?;
        let (path, links) = self.visible_links(row, column)?;
        Some(
            json!({"row":row,"rowPath":path,"column":column,"start":start,"end":(start+STEP).min(links.len()),"total":links.len()}),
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
            .filter(|v| {
                id.ptr_eq(&Arc::downgrade(&v.generation))
                    && !v.checking
                    && v.mcp_idle()
                    && v.selection.is_none()
            })
            .ok_or("Base changed or busy")?;
        let number = |key: &str| {
            a[key]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("Expected zero-based link position")
        };
        let row = number("linkRow")?;
        let col = number("linkColumn")?;
        let (_, links) = view
            .visible_links(row, col)
            .filter(|(path, _)| a["rowPath"] == *path)
            .ok_or("Check visible row, rowPath and link column")?;
        let start = view
            .link_page
            .filter(|&(r, c, _)| r == row && c == col)
            .map(|p| p.2);
        let page = match a["linkAction"].as_str() {
            Some("show") if links.len() > 1 => Some(0),
            Some("close") if start.is_some() => None,
            Some("next") if start.is_some_and(|i| i + STEP < links.len()) => {
                start.map(|i| i + STEP)
            }
            Some("previous") if start.is_some_and(|i| i >= STEP) => start.map(|i| i - STEP),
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
                    let opening = pane_type(a)?;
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
                if !self.open_base_link(at, id, (row, col, n), pane_type(a)?, w, cx) {
                    return Err("Target or host unavailable");
                }
                return Ok(json!({"dispatched":true}));
            }
            _ => return Err("Check link action and current link panel"),
        };
        view.link_page = page.map(|i| (row, col, i));
        cx.notify();
        Ok(json!({"dispatched":true,"linkPanel":view.link_panel()}))
    }
}

#[cfg(test)]
mod placement_tests {
    use super::*;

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
