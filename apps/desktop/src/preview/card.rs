use super::*;

impl Hover {
    pub(crate) fn over_card(&self, p: Point<Pixels>) -> bool {
        self.bounds.get().is_some_and(|b| b.contains(&p))
    }

    // Only bridge the gap from the trigger to the near edge of the card.
    // Once inside, leaving the card should immediately restore normal hover.
    pub(crate) fn keep_at(&self, p: Point<Pixels>) -> bool {
        if self.pinned { return true; }
        let Some(b) = self.bounds.get() else {
            return self.position == p;
        };
        if b.contains(&p) {
            self.entered.set(true);
            return true;
        }
        if self.entered.get() {
            return false;
        }
        let d = p - self.position;
        let x = self.position.x.clamp(b.left(), b.right()) - self.position.x;
        let y = self.position.y.clamp(b.top(), b.bottom()) - self.position.y;
        // A diagonal approach towards a line near the middle can cross
        // another link before reaching the card. Widen only towards the card.
        let near = |a: Pixels, end: Pixels, cross: Pixels, gap: Pixels| {
            let allowance = if cross * f32::from(gap).signum() > px(0.) {
                cross.abs().min(gap.abs()) * 4.
            } else {
                px(0.)
            };
            let margin = px(5.);
            if end < px(0.) {
                a <= margin && a >= end - margin - allowance
            } else if end > px(0.) {
                a >= -margin && a <= end + margin + allowance
            } else {
                a.abs() <= margin + allowance
            }
        };
        near(d.x, x, d.y, y) && near(d.y, y, d.x, x)
    }
}

#[derive(Clone)]
pub(super) struct Navigation {
    pub(super) desk: WeakEntity<Desk>,
    host: Option<AnyWindowHandle>,
    pub(super) generation: std::sync::Weak<()>,
}

#[derive(Clone)]
pub(super) enum Destination {
    Target(PreviewTarget),
    Tag(String),
    Resolved(String, String),
}

impl Navigation {
    pub(super) fn new(h: &Hover, host: Option<AnyWindowHandle>) -> Self {
        Self {
            desk: h.desk.clone(),
            host,
            generation: Arc::downgrade(&h.generation),
        }
    }
    pub(super) fn visit_body(&self, dest: Destination, mods: Modifiers, w: &mut Window, cx: &mut App) {
        if mods.alt && !mods.shift && !mods.control && !mods.platform && dest.preview_target().is_some() {
            let _ = self.desk.update(cx, |d, cx| {
                if d.hover.as_ref().is_some_and(|h| self.generation.ptr_eq(&Arc::downgrade(&h.generation))) {
                    let _ = d.travel_preview(Some(dest), false, cx);
                }
            });
            return;
        }
        self.visit(dest, mods, w, cx);
    }

    pub(super) fn visit(&self, dest: Destination, mods: Modifiers, w: &mut Window, cx: &mut App) {
        let desk = self.desk.clone();
        let token = self.generation.clone();
        let visit = move |w: &mut Window, cx: &mut App| {
            let _ = desk.update(cx, |s, cx| {
                if s.move_progress.is_some()
                    || !s.workspace.page_preview
                    || !s.hover.as_ref().is_some_and(|h| {
                        token.ptr_eq(&Arc::downgrade(&h.generation)) && h.valid(s, cx)
                    })
                {
                    return;
                }
                let base = s.hover.as_ref().and_then(|h|h.result.as_ref()?.as_ref().ok())
                    .and_then(|data|data.base.as_ref().map(|base|(&data.path,base)));
                if let Some((path,base))=base && s.v.base_changed(path,&base.revision) {
                    s.dismiss_hover(cx);
                    s.status = s.appearance.language.text("База изменилась. Откройте предпросмотр заново",
                        "Base changed. Reopen the preview").into();
                    cx.notify();
                    return;
                }
                s.dismiss_hover(cx);
                match dest {
                    Destination::Resolved(path, fragment) => {
                        s.dispatch_base_target(None, path, fragment, w, cx);
                    }
                    Destination::Tag(name) => {
                        s.select_tag(&name, mods.control || mods.platform, w, cx)
                    }
                    Destination::Target(PreviewTarget::Link(from, link)) => {
                        s.action(Cmd::clicked_link(from, link, mods, false), w, cx)
                    }
                    Destination::Target(PreviewTarget::PdfPage(path, page)) => {
                        s.action(Cmd::OpenFragment(path, format!("#page={page}")), w, cx);
                    }
                    Destination::Target(PreviewTarget::BaseView(path, index, name)) => {
                        s.open_base_selection(path, name.is_none().then_some(index), name, w, cx);
                    }
                    Destination::Target(PreviewTarget::Visit {path, revision, byte}) => {
                        s.action(Cmd::Open(path.clone()), w, cx);
                        if !s.special_view() && s.graph.is_none()
                            && let Some(t) = s.tabs.get(s.active).filter(|t| t.n.path == path
                                && !t.opening && t.popout.is_none() && t.conflict.is_none())
                            && let field = t.e.read(cx)
                            && !field.is_composing() && byte <= field.text().len()
                            && field.text().is_char_boundary(byte)
                            && s.v.buffer_revision(&t.n, &field.value()).ok().as_ref() == Some(&revision)
                        {
                            let row = field.text().byte_to_line_idx(byte, ropey::LineType::LF);
                            s.jump_in_mode(row as u32, w, cx);
                        }
                    }
                    Destination::Target(PreviewTarget::File(path, row)) => {
                        s.action(Cmd::Open(path.clone()), w, cx);
                        if let Some(row) = row
                            && s.tabs
                                .get(s.active)
                                .is_some_and(|t| t.n.path == path && t.popout.is_none())
                            && !s.special_view()
                            && s.graph.is_none()
                        {
                            s.jump_in_mode(row, w, cx);
                        }
                    }
                }
            });
        };
        if let Some(host) = self.host {
            let _ = host.update(cx, |_, parent, cx| {
                visit(parent, cx);
                parent.activate_window();
            });
        } else {
            visit(w, cx);
        }
    }

    pub(super) fn targets(line: &vault::ReadingLine) -> Vec<(std::ops::Range<usize>, Destination)> {
        line.spans
            .iter()
            .filter_map(|(range, span)| {
                let dest = match span {
                    vault::Inline::Tag(name) => Destination::Tag(name.clone()),
                    vault::Inline::Link { from, target } => {
                        Destination::Target(PreviewTarget::Link(from.clone(), target.clone()))
                    }
                    vault::Inline::Picture(pic) => {
                        Destination::Target(PreviewTarget::File(pic.path.clone(), None))
                    }
                    _ => return None,
                };
                Some((range.clone(), dest))
            })
            .collect()
    }

    pub(super) fn fold_button(
        &self,
        row: usize,
        kind: &'static str,
        closed: bool,
        descendants: bool,
    ) -> impl IntoElement {
        let nav = self.clone();
        let label = if closed {
            "Развернуть"
        } else {
            "Свернуть"
        };
        div()
            .id((kind, row))
            .role(Role::Button)
            .aria_label(label)
            .flex_none()
            .w(px(17.))
            .text_center()
            .cursor_pointer()
            .rounded_sm()
            .hover(|d| d.bg(rgba(0x88888830)))
            .child(if closed { "▸" } else { "▾" })
            .on_click(move |e: &ClickEvent, _, cx| {
                cx.stop_propagation();
                let _ = nav.desk.update(cx, |desk, cx| {
                    if desk
                        .hover
                        .as_ref()
                        .is_some_and(|h| nav.generation.ptr_eq(&Arc::downgrade(&h.generation)))
                    {
                        let _ = desk.set_preview_fold(
                            row,
                            kind,
                            !closed,
                            descendants && e.modifiers().shift,
                            cx,
                        );
                    }
                });
            })
    }

    pub(super) fn code_header(&self, row: usize, code: &vault::LiveCode, color: Rgba) -> Div {
        let nav = self.clone();
        let label = if code.language.is_empty() {
            "Код"
        } else {
            code.language.as_ref()
        };
        div()
            .flex()
            .items_center()
            .text_color(color)
            .text_xs()
            .py_1()
            .child(div().flex_1().truncate().child(label.to_owned()))
            .when(!code.contents.is_empty(), |d| {
                d.child(
                    div()
                        .id(("copy-preview-code", row))
                        .role(Role::Button)
                        .aria_label("Копировать код из предпросмотра")
                        .rounded_sm()
                        .px_1()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgba(0x88888848)))
                        .child("Копировать")
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = nav.desk.update(cx, |desk, cx| {
                                if desk.hover.as_ref().is_some_and(|h| {
                                    nav.generation.ptr_eq(&Arc::downgrade(&h.generation))
                                }) {
                                    let _ = desk.copy_preview_text(row, CopyPreview::Code, cx);
                                }
                            });
                        }),
                )
            })
    }

    pub(super) fn formula_button(&self, row: usize, index: usize, f: &vault::Figure) -> AnyElement {
        let nav = self.clone();
        let label = format!("Копировать LaTeX · {}", reading::source::cell_label(index, &f.source));
        div().id(("preview-formula", index))
            .role(Role::Button)
            .aria_label(label.clone())
            .rounded_sm().px_1().cursor_pointer()
            .hover(|d| d.bg(rgba(0x88888848)))
            .child(format!("LaTeX {}", index + 1))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(label.clone()).build(w, cx))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = nav.desk.update(cx, |desk, cx| {
                    if desk.hover.as_ref().is_some_and(|h| {
                        nav.generation.ptr_eq(&Arc::downgrade(&h.generation))
                    }) {
                        let _ = desk.copy_preview_text(row, CopyPreview::Formula(index), cx);
                    }
                });
            })
            .into_any_element()
    }

    pub(super) fn copy_button(
        &self,
        row: usize,
        column: usize,
        cell: Stateful<Div>,
        color: Rgba,
        lang: vault::UiLanguage,
    ) -> Stateful<Div> {
        let hint = lang.text("Копировать текст ячейки", "Copy cell text");
        let nav = self.clone();
        cell.group("preview-cell").relative().pr(px(21.)).child(
            div()
                .id("copy-preview-text")
                .role(Role::Button)
                .aria_label(hint)
                .absolute()
                .right_0()
                .top_0()
                .w(px(20.))
                .h(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(color)
                .invisible()
                .group_hover("preview-cell", |d| d.visible())
                .cursor_pointer()
                .rounded_sm()
                .hover(|d| d.bg(rgba(0x88888848)))
                .tooltip(move |w, cx| {
                    gpui_component::tooltip::Tooltip::new(hint).build(w, cx)
                })
                .child("⧉")
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let _ =
                        nav.desk.update(cx, |desk, cx| {
                            if desk.hover.as_ref().is_some_and(|h| {
                                nav.generation.ptr_eq(&Arc::downgrade(&h.generation))
                            }) {
                                let _ = desk.copy_preview_text(row, CopyPreview::Cell(column), cx);
                            }
                        });
                }),
        )
    }

    pub(super) fn inline(
        &self,
        i: usize,
        line: &vault::ReadingLine,
        part: std::ops::Range<usize>,
        text: StyledText,
    ) -> AnyElement {
        let targets = Self::targets(line)
            .into_iter()
            .filter_map(|(range, dest)| {
                if range.start < part.start || range.end > part.end {
                    return None;
                }
                Some(((range.start - part.start)..(range.end - part.start), dest))
            })
            .collect::<Vec<_>>();
        if targets.is_empty() {
            return text.into_any_element();
        }
        let layout = text.layout().clone();
        let ranges = targets.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>();
        let hit = move |pos| {
            let index = layout.index_for_position(pos).ok()?;
            ranges.iter().position(|r| r.contains(&index))
        };
        let hover = hit.clone();
        let cursor = canvas(
            |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, box_id, w, _| {
                if box_id.is_hovered(w) && hover(w.mouse_position()).is_some() {
                    w.set_cursor_style(CursorStyle::PointingHand, &box_id);
                }
            },
        )
        .absolute()
        .inset_0();
        let nav = self.clone();
        div()
            .id(SharedString::from(format!("preview-line-{i}-{}", part.start)))
            .relative()
            .min_w_0()
            .max_w_full()
            .child(text)
            .child(cursor)
            .on_click(move |e: &ClickEvent, w, cx| {
                let Some(j) = hit(e.position()) else { return };
                if let ClickEvent::Mouse(mouse) = e
                    && hit(mouse.down.position) != Some(j)
                {
                    return;
                }
                cx.stop_propagation();
                nav.visit_body(targets[j].1.clone(), e.modifiers(), w, cx);
            })
            .into_any_element()
    }
}
