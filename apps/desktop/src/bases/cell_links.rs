use super::*;
use vault::bases::{CellLink, Row};

type Location = Option<(Host, usize)>;
type Position = (usize, usize, usize);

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
            Some(LocalMedia::Picture) => Ok(self.action(Cmd::Open(path), w, cx)),
            None if self.v.is_board(&path) => Ok(self.action(Cmd::Open(path), w, cx)),
            None => Err(format!("Файл не найден · {path}")),
        };
        if let Err(message) = result {
            self.status = message;
        }
        cx.notify();
    }

    fn open_base_link(
        &mut self,
        at: Location,
        id: &std::sync::Weak<()>,
        pos: Position,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (row, col, n) = pos;
        let Some(view) = self
            .panel_mut(at, id)
            .filter(|v| id.ptr_eq(&Arc::downgrade(&v.generation)))
        else {
            return;
        };
        let Some(target) = view
            .data
            .as_ref()
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.table.as_ref().ok())
            .and_then(|t| t.rows.get(row))
            .and_then(|item| item.link_cells.get(&col))
            .and_then(|links| links.get(n))
        else {
            return;
        };
        if !target.available {
            return;
        }
        let path = target.path.clone();
        let fragment = target.fragment.clone();
        let note = self.v.contains_note(&path);
        if !(note
            || self.v.is_board(&path)
            || self.v.is_base(&path)
            || self.v.local_media(&path).is_some())
        {
            return;
        }
        match at {
            Some((Host::Window(editor), _)) => {
                self.open_window_target(editor, path, WindowAction::Computed(fragment), w, cx);
                return;
            }
            Some((Host::Pane(pane), _)) if !self.focus_base_host(pane, w, cx) => return,
            _ => {}
        }
        let command = if fragment.is_empty() {
            Cmd::Open(path)
        } else if note {
            Cmd::Follow(path, fragment)
        } else {
            Cmd::OpenFragment(path, fragment)
        };
        self.action(command, w, cx)
    }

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
        let Some(links) = item.link_cells.get(&col).filter(|v| !v.is_empty()) else {
            return field.into_any_element();
        };
        let single = links.len() == 1;
        let disabled = single && !links[0].available;
        let hint = if disabled {
            format!("Цель недоступна · {}{}", links[0].path, links[0].fragment)
        } else if single {
            format!("{}{}", links[0].path, links[0].fragment)
        } else {
            format!("Показать ссылки · {}", links.len())
        };
        let id = Arc::downgrade(&view.generation);
        let position = (view.sort, view.offset);
        field
            .id(("base-linked-cell", row * 64 + col))
            .when(disabled, |d| d.opacity(0.65))
            .when(!disabled, |d| {
                d.cursor_pointer()
                    .text_color(self.accent())
                    .hover(|d| d.underline())
            })
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(hint.clone()).build(w, cx))
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                if disabled
                    || !s
                        .panel_mut(at, &id)
                        .is_some_and(|v| (v.sort, v.offset) == position)
                {
                    return;
                }
                if single {
                    s.open_base_link(at, &id, (row, col, 0), w, cx)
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
        const STEP: usize = 3;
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
            .child(format!("{}–{} из {count}", start + 1, end));
        for (key, label, next) in [
            ("links-prev", "←", start.checked_sub(STEP)),
            ("links-next", "→", (end < count).then_some(end)),
            ("links-close", "Закрыть", None),
        ] {
            if next.is_none() && key != "links-close" {
                continue;
            }
            let id = Arc::downgrade(&view.generation);
            bar = bar.child(
                div()
                    .id(key)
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
            if !link.available {
                panel = panel.child(
                    div()
                        .opacity(0.65)
                        .truncate()
                        .child(format!("Недоступно · {title}")),
                );
                continue;
            }
            let id = Arc::downgrade(&view.generation);
            panel = panel.child(
                div()
                    .id(("base-link-path", index))
                    .cursor_pointer()
                    .text_color(self.accent())
                    .hover(|d| d.underline())
                    .truncate()
                    .child(title)
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(path.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |s, _, w, cx| {
                        cx.stop_propagation();
                        if s.panel_mut(at, &id)
                            .is_some_and(|v| v.link_page == Some(pos))
                        {
                            s.open_base_link(at, &id, (row, col, index), w, cx);
                        }
                    })),
            );
        }
        panel
    }
}
