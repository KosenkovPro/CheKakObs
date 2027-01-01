use super::*;
use vault::mentions::{PAGE_SIZE, Source};

impl Panel {
    pub(super) fn clear_cursor(&mut self) {
        self.cursor.select(None);
        self.requested_hit = None;
    }
    pub(super) fn choose(&mut self, s: usize, c: Choice) {
        self.selected_section = s;
        self.cursor.select(Some(c));
    }
    pub(super) fn mark(&self, d: &Desk, s: usize, c: Choice, row: Div) -> Div {
        if self.selected_section == s {
            self.cursor.row(row, c, &self.scroll, d)
        } else {
            row
        }
    }
    fn groups(&self, s: usize) -> Option<&[Source]> {
        let r = self.result.as_ref()?.as_ref().ok()?;
        Some(if s == 0 { &r.linked } else { &r.plain })
    }
    pub(super) fn choice(&self, s: usize) -> Option<Choice> {
        if s != self.selected_section || self.folded[s] {
            return None;
        }
        let (i, h) = self.cursor.selected?;
        if i / PAGE != self.page[s] / PAGE {
            return None;
        }
        let g = self.source(s, i, self.groups(s)?.get(i)?);
        if let Some(hit) = h
            && (self.closed(s, g) || !(g.offset..g.offset + g.hits.len()).contains(&hit))
        {
            return None;
        }
        Some((i, h))
    }
    pub(super) fn selected_repeat(&self, review: &Selection) -> Option<usize> {
        let (i, hit) = self.choice(1)?;
        if i != review.group {
            return None;
        }
        let source = self.source(1, i, self.groups(1)?.get(i)?);
        let j = hit?.checked_sub(source.offset)?;
        review.members.contains(&j).then_some(j)
    }

    fn closed(&self, s: usize, g: &Source) -> bool {
        self.collapsed ^ self.exceptions[s].contains(&g.path)
    }
    fn step(&mut self, only: Option<usize>, dir: &str) -> Option<(usize, usize, usize, usize)> {
        let available = |s: usize| {
            only.is_none_or(|k| k == s)
                && !self.folded[s]
                && self.groups(s).is_some_and(|g| !g.is_empty())
        };
        let reverse = matches!(dir, "up" | "pageUp" | "last");
        let mut s = self.selected_section;
        if !available(s) || self.choice(s).is_none() || matches!(dir, "first" | "last") {
            s = reverse as usize;
            if !available(s) {
                s = 1 - s;
            }
            if !available(s) {
                return None;
            }
        }
        let groups = self.groups(s)?;
        let n = groups.len();
        let (mut i, mut h) = self.choice(s).unwrap_or((self.page[s], None));
        let g = self.source(s, i, groups.get(i)?);
        let open = !self.closed(s, g);
        let mut tail = false;
        if dir == "first" {
            i = 0;
            h = None
        } else if dir == "last" {
            i = n - 1;
            tail = true;
            h = None
        } else if self.choice(s).is_none() {
            if reverse {
                i = (self.page[s] + PAGE).min(n) - 1;
                tail = true;
            }
        } else {
            match dir {
                "left" | "right" => {
                    if dir == "left" && h.is_some() {
                        h = None
                    } else if open != (dir == "right") {
                        let path = g.path.clone();
                        if !self.exceptions[s].remove(&path) {
                            self.exceptions[s].insert(path);
                        }
                        self.choose(s, (i, None));
                        return None;
                    } else if open && !g.hits.is_empty() {
                        h = Some(g.offset)
                    }
                }
                "pageDown" | "pageUp" => {
                    i = if reverse {
                        i.saturating_sub(PAGE)
                    } else {
                        (i + PAGE).min(n - 1)
                    };
                    h = None;
                }
                "up" => {
                    if let Some(j) = h {
                        h = j.checked_sub(1)
                    } else if i > 0 {
                        i -= 1;
                        tail = true
                    } else if s == 1 && available(0) {
                        s = 0;
                        i = self.groups(s)?.len() - 1;
                        tail = true
                    }
                }
                "down" => {
                    let next = h.map_or(g.offset, |j| j + 1);
                    if open && !g.hits.is_empty() && next < g.count {
                        h = Some(next)
                    } else if i + 1 < n {
                        i += 1;
                        h = None
                    } else if s == 0 && available(1) {
                        s = 1;
                        i = 0;
                        h = None
                    }
                }
                _ => return None,
            }
        }
        if self.page[s] != i / PAGE * PAGE {
            self.page[s] = i / PAGE * PAGE;
            self.detail[s] = None;
            self.stamp = Arc::new(());
        }
        let g = self.source(s, i, self.groups(s)?.get(i)?);
        if tail && !self.closed(s, g) && !g.hits.is_empty() {
            h = g.count.checked_sub(1)
        }
        if let Some(j) = h
            && !(g.offset..g.offset + g.hits.len()).contains(&j)
        {
            return Some((s, i, j / PAGE_SIZE * PAGE_SIZE, j));
        }
        self.choose(s, (i, h));
        None
    }
}

impl Desk {
    pub(super) fn move_mention(
        &mut self,
        owner: Option<EntityId>,
        only: Option<usize>,
        dir: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.mentions_mut(owner) else {
            return;
        };
        if p.pending.is_some() {
            return;
        }
        if let Some((s, i, offset, hit)) = p.step(only, dir) {
            let stamp = p.stamp.clone();
            self.request_mentions(owner, s, i, offset, stamp, cx);
            if let Some(p) = self.mentions_mut(owner)
                && p.pending.is_some()
            {
                p.requested_hit = Some(hit)
            }
        }
        cx.notify()
    }
    pub(super) fn mention_key(
        &mut self,
        owner: Option<EntityId>,
        host: Option<AnyWindowHandle>,
        only: Option<usize>,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.jump_busy(cx) || cx.has_active_drag() || self.mcp_dialog_open() {
            return;
        }
        let format = self.workspace.links;
        let Some(p) = self.mentions_mut(owner) else {
            return;
        };
        let q = p.filter.read(cx);
        if !q.focus_handle(cx).is_focused(w) || q.is_composing() {
            return;
        }
        let empty = q.value().is_empty();
        let stale = p.query != q.value().as_ref();
        let dir = crate::sidebar::link_cursor::direction(e, empty);
        let key = e.keystroke.key.as_str();
        let save =
            only != Some(0) && p.review.is_some() && crate::hotkeys::save_mentions(&e.keystroke);
        if !save && dir.is_none() && !matches!(key, "enter" | "escape") {
            return;
        }
        cx.stop_propagation();
        w.prevent_default();
        if key == "escape" {
            if e.is_held {
                return;
            }
            if only != Some(0) && p.review.is_some() {
                let stamp = p.stamp.clone();
                self.mention_op(owner, Op::CancelReview(stamp), w, cx);
            } else if empty {
                self.mention_op(owner, Op::Filter, w, cx)
            } else {
                p.filter.update(cx, |q, cx| q.set_value("", w, cx));
                self.watch_panel(owner, cx)
            }
            return;
        }
        self.watch_panel(owner, cx);
        let Some(p) = self.mentions_mut(owner) else {
            return;
        };
        if p.pending.is_some() || stale {
            return;
        }
        if let Some(dir) = dir {
            self.move_mention(owner, only, dir, cx);
            return;
        }
        if e.is_held {
            return;
        }
        let s = only.unwrap_or(p.selected_section);
        let m = e.keystroke.modifiers;
        let preview = m.alt && !m.control && !m.platform && !m.shift;
        // An implicit first result may open, but must never become a write target.
        let active = p.review.as_ref().and_then(|r| p.selection(r.group, format));
        let member = active.and_then(|r| p.selected_repeat(r));
        if save || (s == 1 && member.is_some() && !m.alt && !m.control && !m.platform) {
            let (Some(r), Some(j)) = (active, member) else {
                return;
            };
            if s != 1 {
                return;
            }
            let stamp = p.stamp.clone();
            let op = if save {
                if r.selected.is_empty() {
                    return;
                }
                Op::SaveReview(r.group, r.seed, stamp)
            } else if m.shift {
                Op::MarkReview(
                    r.group,
                    Mark::All(r.selected.len() != r.members.len()),
                    stamp,
                )
            } else {
                Op::MarkReview(r.group, Mark::One(j, !r.selected.contains(&j)), stamp)
            };
            self.mention_op(owner, op, w, cx);
            return;
        }
        if preview && s == 1 {
            let Some((i, Some(hit))) = p.choice(1) else {
                return;
            };
            let Some(base) = p.groups(1).and_then(|groups| groups.get(i)) else {
                return;
            };
            let g = p.source(1, i, base);
            let j = hit - g.offset;
            if active.is_none() && g.repeated(j).is_some() {
                let stamp = p.stamp.clone();
                self.mention_op(owner, Op::Review(i, j, stamp), w, cx);
            }
            return;
        }
        if p.choice(s).is_none() {
            p.step(only, "down");
        }
        let s = only.unwrap_or(p.selected_section);
        let Some((i, h)) = p.choice(s) else { return };
        let Some(base) = p.groups(s).and_then(|groups| groups.get(i)) else {
            return;
        };
        let g = p.source(s, i, base);
        let path = g.path.clone();
        let hit = h.map(|j| g.hits[j - g.offset].navigation());
        let stamp = p.stamp.clone();
        self.route_backlink(
            owner,
            host,
            stamp,
            path,
            hit,
            SearchOpen::from_modifiers(e.keystroke.modifiers),
            w,
            cx,
        );
    }
}
