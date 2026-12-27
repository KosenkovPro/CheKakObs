use super::*;

impl Hover {
    pub(crate) fn over_card(&self, p: Point<Pixels>) -> bool {
        self.bounds.get().is_some_and(|b| b.contains(&p))
    }

    // Only bridge the gap from the trigger to the near edge of the card.
    // Once inside, leaving the card should immediately restore normal hover.
    pub(crate) fn keep_at(&self, p: Point<Pixels>) -> bool {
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
    desk: WeakEntity<Desk>,
    host: Option<AnyWindowHandle>,
    generation: std::sync::Weak<()>,
}

#[derive(Clone)]
pub(super) enum Destination {
    Target(PreviewTarget),
    Tag(String),
}

impl Navigation {
    pub(super) fn new(h: &Hover, host: Option<AnyWindowHandle>) -> Self {
        Self {
            desk: h.desk.clone(),
            host,
            generation: Arc::downgrade(&h.generation),
        }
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
                s.dismiss_hover(cx);
                match dest {
                    Destination::Tag(name) => {
                        s.select_tag(&name, mods.control || mods.platform, w, cx)
                    }
                    Destination::Target(PreviewTarget::Link(from, link)) => {
                        s.action(Cmd::clicked_link(from, link, mods, false), w, cx)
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

    pub(super) fn inline(
        &self,
        i: usize,
        line: &vault::ReadingLine,
        text: StyledText,
    ) -> AnyElement {
        let targets = Self::targets(line);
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
            .id(("preview-line", i))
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
                nav.visit(targets[j].1.clone(), e.modifiers(), w, cx);
            })
            .into_any_element()
    }
}
