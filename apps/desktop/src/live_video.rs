use super::*;

/// A projected control belongs to one editor snapshot, including in split panes.
pub(crate) struct Attachment {
    owner: EntityId,
    source: Rope,
    path: String,
    marker: usize,
    pub(crate) media: vault::MediaEmbed,
}

impl Attachment {
    pub(crate) fn valid(&self, s: &Desk, pane: PaneTarget, cx: &App) -> bool {
        if !s.workspace.live {
            return false;
        }
        s.live_views()
            .any(|t| t.target == pane && !t.reading && self.matches(&t, cx))
    }

    pub(crate) fn valid_window(&self, d: &Desk, h: AnyWindowHandle, cx: &App) -> bool {
        d.workspace.live
            && !d.pdf.windows.contains_key(&h.window_id())
            && d.window_tab(h)
                .is_some_and(|t| !t.opening && self.matches(&t.surface(), cx))
    }

    fn matches(&self, t: &Surface<'_>, cx: &App) -> bool {
        if t.e.entity_id() != self.owner || t.path != self.path {
            return false;
        }
        let e = t.e.read(cx);
        !e.is_composing()
            && ropes_are_instances(e.text(), &self.source)
            && t.live.0.borrow().as_ref().is_some_and(|p| {
                ropes_are_instances(&p.source, &self.source)
                    && !p.active.iter().any(|a| a.contains(&self.marker))
            })
    }

    pub(crate) fn slot(&self, row: usize) -> (usize, u32, u32) {
        let (w, h) = self.media.size.unwrap_or((720, None));
        (row, w.max(128), h.unwrap_or((w.max(128) * 9).div_ceil(16)))
    }
}

pub(crate) struct Press {
    at: Point<Pixels>,
    pub(crate) row: usize,
    pub(crate) attachment: Rc<Attachment>,
}

impl Surface<'_> {
    fn media_at(&self, vault: &vault::Vault, pos: Point<Pixels>, cx: &App) -> Option<Press> {
        let snapshot = self.live.0.borrow();
        let snapshot = snapshot.as_ref()?;
        if snapshot.media.standalone.is_empty() {
            return None;
        }
        let Hit::Link(Cmd::Link(_, target)) =
            self.target_at(snapshot, pos, Modifiers::default(), cx)?
        else {
            return None;
        };
        let row = self.e.read(cx).hit_test(pos)?.row?;
        let embeds = &snapshot.media.embeds;
        let i = embeds.partition_point(|(line, _, _)| *line < row);
        let (line, range, raw) = embeds.get(i)?;
        if *line != row || !snapshot.media.standalone.contains(&range.start) {
            return None;
        }
        Some(Press {
            row,
            at: pos,
            attachment: self.media_attachment(vault, snapshot, range.start, raw, &target)?,
        })
    }

    fn media_attachment(
        &self,
        vault: &vault::Vault,
        snapshot: &Snapshot,
        marker: usize,
        raw: &str,
        target: &str,
    ) -> Option<Rc<Attachment>> {
        let path = vault
            .video_target(self.path, target)
            .or_else(|| vault.audio_target(self.path, target))?
            .ok()?;
        let media = vault::MediaEmbed::new(
            path,
            vault::MediaTime::parse(target).ok()?,
            raw.strip_prefix('!')?,
            target,
        );
        Some(Rc::new(Attachment {
            owner: self.e.entity_id(),
            source: snapshot.source.clone(),
            path: self.path.into(),
            marker,
            media,
        }))
    }

    pub(super) fn press_media(&self, v: &vault::Vault, ev: &MouseDownEvent, cx: &App) -> bool {
        self.live.1.media_press.borrow_mut().take();
        if ev.button != MouseButton::Left
            || ev.click_count != 1
            || ev.modifiers != Modifiers::default()
        {
            return false;
        }
        let Some(press) = self.media_at(v, ev.position, cx) else {
            return false;
        };
        if let Some(snapshot) = self.live.0.borrow_mut().as_mut() {
            snapshot.press = None;
        }
        self.live.1.media_press.replace(Some(press));
        true
    }

    pub(super) fn release_media(&self, ev: &MouseUpEvent, cx: &App) -> Option<Press> {
        let press = self.live.1.media_press.borrow_mut().take()?;
        let e = self.e.read(cx);
        if ev.button != MouseButton::Left
            || ev.modifiers != Modifiers::default()
            || (press.at.x - ev.position.x).abs() > px(3.)
            || (press.at.y - ev.position.y).abs() > px(3.)
            || !ropes_are_instances(e.text(), &press.attachment.source)
            || !e
                .range_to_bounds(&(press.attachment.marker..press.attachment.marker + 1))
                .is_some_and(|b| b.contains(&ev.position))
        {
            return None;
        }
        Some(press)
    }
}
impl Desk {
    pub(super) fn activate_media(
        &mut self,
        pane: PaneTarget,
        press: Press,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !press.attachment.valid(self, pane, cx) {
            return;
        }
        let file = press.attachment.media.path.clone();
        let time = press.attachment.media.time;
        let anchor = web::Anchor::editor(pane, press.row, press.attachment);
        if self.v.local_media(&file) == Some(vault::LocalMedia::Audio) {
            if let Err(message) = self.play_audio(Ok(file), time, Some(anchor), w, cx) {
                self.status = message;
            }
        } else {
            self.play_inline(anchor, file, time, w, cx);
        }
        cx.notify();
    }
}

impl Tab {
    pub(crate) fn media_rows(
        &self,
        vault: &vault::Vault,
        cx: &App,
    ) -> Result<Vec<(usize, Rc<Attachment>)>, &'static str> {
        let surface = self.surface();
        let data = surface.live.0.borrow();
        let snapshot = data
            .as_ref()
            .filter(|s| ropes_are_instances(surface.e.read(cx).text(), &s.source))
            .ok_or("Wait for Live Preview")?;
        Ok(snapshot
            .media
            .embeds
            .iter()
            .filter_map(|(row, range, raw)| {
                if !snapshot.media.standalone.contains(&range.start) {
                    return None;
                }
                let offset = range.start + 1;
                let first = snapshot.spans.partition_point(|(s, _)| s.start < offset);
                let target = snapshot.spans[first..]
                    .iter()
                    .take_while(|(s, _)| s.start == offset)
                    .find_map(|(_, style)| match style {
                        LiveStyle::Link(target) => Some(target),
                        _ => None,
                    })?;
                let first = snapshot
                    .parts
                    .partition_point(|(s, _)| s.start < range.start);
                if !snapshot.parts[first..]
                    .iter()
                    .take_while(|(r, _)| r.start == range.start)
                    .any(|(r, ch)| r.len() == 1 && *ch == Some('▶'))
                {
                    return None;
                }
                Some((
                    *row,
                    surface.media_attachment(vault, snapshot, range.start, raw, target)?,
                ))
            })
            .collect())
    }
}
impl Tab {
    pub(crate) fn picture_rows(
        &self,
        cx: &App,
    ) -> Result<Vec<(usize, usize, String)>, &'static str> {
        let surface = self.surface();
        let data = surface.live.0.borrow();
        let snapshot = data
            .as_ref()
            .filter(|s| ropes_are_instances(surface.e.read(cx).text(), &s.source))
            .ok_or("Wait for Live Preview")?;
        Ok(snapshot
            .media
            .pictures
            .iter()
            .filter(|(_, r, _)| {
                !snapshot
                    .active
                    .iter()
                    .any(|a| a.start < r.end && r.start < a.end)
            })
            .map(|(row, r, p)| (*row, r.start, p.path.clone()))
            .collect())
    }
}
impl Attachment {
    pub(crate) fn reveal(&self, editor: &Entity<EditorState>, cx: &mut App) {
        reveal_embed(self.marker, editor, cx);
    }
}
pub(crate) fn reveal_embed(marker: usize, editor: &Entity<EditorState>, cx: &mut App) {
    editor.update(cx, |e, cx| {
        let row = e.text().byte_to_line_idx(marker, LineType::LF);
        let ancestors = e
            .display_map()
            .folded_ranges()
            .iter()
            .filter(|r| r.start_line < row && row < r.end_line)
            .map(|r| r.start_line)
            .collect::<Vec<_>>();
        for line in ancestors {
            e.set_folded(line, false, cx);
        }
        e.restore_viewport(e.scroll_offset(), Some((marker, 0)), cx);
    });
}
