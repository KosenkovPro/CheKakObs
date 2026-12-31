use super::*;

/// A projected control belongs to one editor snapshot, including in split panes.
pub(crate) struct Attachment {
    owner: EntityId,
    mirror: Option<MirrorSource>,
    source: Rope,
    path: String,
    marker: usize,
    pub(crate) media: vault::MediaEmbed,
}

struct MirrorSource {
    editor: EntityId,
    text: Rope,
    revision: String,
}

impl Attachment {
    pub(crate) fn editor_id(&self) -> EntityId {
        self.mirror_id().unwrap_or(self.owner)
    }

    pub(crate) fn mirror_id(&self) -> Option<EntityId> {
        self.mirror.as_ref().map(|m| m.editor)
    }

    fn matches_mirror(&self, d: &Desk, link: &crate::popout::linked::Linked, cx: &App) -> bool {
        let Some(m) = &self.mirror else { return false };
        let Some(tab) = d.link_source(link.source) else {
            return false;
        };
        let Some(editor) = link.editor() else {
            return false;
        };
        let field = editor.read(cx);
        let writer = tab.e.read(cx);
        d.note_live(tab)
            && !tab.opening
            && tab.conflict.is_none()
            && tab.e.entity_id() == self.owner
            && tab.n.path == self.path
            && tab.n.rev == m.revision
            && editor.entity_id() == m.editor
            && link.inline_preview(cx) == Some(true)
            && !field.is_composing()
            && !writer.is_composing()
            && ropes_are_instances(field.text(), &m.text)
            && ropes_are_instances(writer.text(), &self.source)
            && !field
                .selections()
                .into_iter()
                .any(|(r, _)| lines(field.text(), r).contains(&self.marker))
            && tab
                .live
                .0
                .borrow()
                .as_ref()
                .is_some_and(|s| s.projected && ropes_are_instances(&s.source, &self.source))
    }

    pub(crate) fn valid(&self, s: &Desk, pane: PaneTarget, cx: &App) -> bool {
        if !s.live_in_pane(pane) {
            return false;
        }
        if self.mirror.is_some() {
            return s
                .pane_link(pane)
                .is_some_and(|link| self.matches_mirror(s, link, cx));
        }
        s.live_views()
            .any(|t| t.target == pane && !t.reading && self.matches(&t, cx))
    }

    pub(crate) fn valid_window(&self, d: &Desk, h: AnyWindowHandle, cx: &App) -> bool {
        if let Some(id) = self.mirror_id() {
            return d
                .visible_link_editor(id, Some(h))
                .is_some_and(|link| self.matches_mirror(d, link, cx));
        }
        d.window_tab(h).is_some_and(|t| d.note_live(t))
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
            mirror: None,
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
    pub(crate) fn activate_media(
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

impl Surface<'_> {
    pub(crate) fn media_rows(
        &self,
        vault: &vault::Vault,
        revision: &str,
        mirror: Option<&Entity<EditorState>>,
        only_row: Option<usize>,
        cx: &App,
    ) -> Result<Vec<(usize, Rc<Attachment>)>, &'static str> {
        let surface = self;
        let data = surface.live.0.borrow();
        let snapshot = data
            .as_ref()
            .filter(|s| ropes_are_instances(surface.e.read(cx).text(), &s.source))
            .ok_or("Wait for Live Preview")?;
        let embeds = &snapshot.media.embeds;
        let start = only_row.map_or(0, |row| embeds.partition_point(|(line, _, _)| *line < row));
        let active = mirror.map(|field| {
            let state = field.read(cx);
            state
                .selections()
                .into_iter()
                .map(|(r, _)| lines(state.text(), r))
                .collect::<Vec<_>>()
        });
        Ok(embeds[start..]
            .iter()
            .take_while(|(row, _, _)| only_row.is_none_or(|wanted| wanted == *row))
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
                if active
                    .as_ref()
                    .is_some_and(|ranges| ranges.iter().any(|r| r.contains(&range.start)))
                {
                    return None;
                }
                let mut attachment =
                    surface.media_attachment(vault, snapshot, range.start, raw, target)?;
                if let Some(editor) = mirror {
                    Rc::get_mut(&mut attachment)?.mirror = Some(MirrorSource {
                        editor: editor.entity_id(),
                        text: editor.read(cx).text().clone(),
                        revision: revision.to_owned(),
                    });
                }
                Some((*row, attachment))
            })
            .collect())
    }
}
impl Surface<'_> {
    pub(crate) fn pictures_for(
        &self,
        field: &Entity<EditorState>,
        cx: &App,
    ) -> Result<Vec<(usize, usize, String)>, &'static str> {
        let data = self.live.0.borrow();
        let snapshot = data
            .as_ref()
            .filter(|s| ropes_are_instances(self.e.read(cx).text(), &s.source))
            .ok_or("Wait for Live Preview")?;
        let state = field.read(cx);
        let active = state
            .selections()
            .into_iter()
            .map(|(r, _)| lines(state.text(), r))
            .collect::<Vec<_>>();
        Ok(snapshot
            .media
            .pictures
            .iter()
            .filter(|(_, r, _)| !active.iter().any(|a| a.start < r.end && r.start < a.end))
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

impl Desk {
    pub(super) fn sync_player_slots(
        &self,
        media: &live_media::Media,
        host: live_media::PlayerHost,
        cx: &Context<Self>,
    ) -> bool {
        let (video, audio) = match host {
            live_media::PlayerHost::Window(h) => self.window_editor_slots(h, cx),
            live_media::PlayerHost::Pane(pane) => (
                self.editor_video_slot(pane, cx),
                self.editor_audio_row(pane, cx),
            ),
        };
        let changed = media.video.replace(video) != video;
        let audio_changed = media.audio_row.replace(audio) != audio;
        media
            .player_owner
            .replace((video.is_some() || audio.is_some()).then(|| (cx.weak_entity(), host)));
        changed || audio_changed
    }
}

impl crate::popout::linked::Linked {
    pub(crate) fn press_media(&self, d: &Desk, ev: &MouseDownEvent, cx: &App) -> bool {
        let Some(cards) = self.cards() else {
            return false;
        };
        cards.media.media_press.take();
        if ev.button != MouseButton::Left
            || ev.click_count != 1
            || ev.modifiers != Modifiers::default()
            || !d.live_for(self.source)
        {
            return false;
        }
        let Some(marker) = self.play_at(ev.position, cx) else {
            return false;
        };
        let Ok((_, editor)) = d.linked_input(self, cx) else {
            return false;
        };
        let row = editor
            .read(cx)
            .text()
            .byte_to_line_idx(marker, LineType::LF);
        let Some(tab) = d.link_source(self.source) else {
            return false;
        };
        let Ok(items) = tab
            .surface()
            .media_rows(&d.v, &tab.n.rev, Some(&editor), Some(row), cx)
        else {
            return false;
        };
        let Some((_, attachment)) = items.into_iter().find(|(_, a)| a.marker == marker) else {
            return false;
        };
        cards.media.media_press.replace(Some(Press {
            at: ev.position,
            row,
            attachment,
        }));
        true
    }

    pub(crate) fn release_media(&self, d: &Desk, ev: &MouseUpEvent, cx: &App) -> Option<Press> {
        let press = self.cards()?.media.media_press.take()?;
        (ev.button == MouseButton::Left
            && ev.modifiers == Modifiers::default()
            && (press.at.x - ev.position.x).abs() <= px(3.)
            && (press.at.y - ev.position.y).abs() <= px(3.)
            && self.play_at(ev.position, cx) == Some(press.attachment.marker)
            && press.attachment.matches_mirror(d, self, cx))
        .then_some(press)
    }
}
