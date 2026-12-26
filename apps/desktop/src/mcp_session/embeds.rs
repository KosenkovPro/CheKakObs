use super::*;
use live::video::Attachment;
use std::rc::Rc;

pub(crate) struct Target {
    pub row: usize,
    pub path: String,
    pub time: vault::MediaTime,
    pub live: Option<Rc<Attachment>>,
    pub editor: Entity<EditorState>,
}
pub(crate) enum ResultPage {
    List(Value),
    Open(Target),
}
const STALE: &str = "Embed or document changed. Read desktop_media_embeds again.";

impl Desk {
    pub(crate) fn media_catalog(
        &self,
        t: &Tab,
        reader: Option<(&[vault::ReadingLine], &Arc<vault::ReadingSources>)>,
        name: &str,
        a: &Value,
        cx: &App,
    ) -> Result<ResultPage, &'static str> {
        if self.mcp_dialog_open() || self.jump_busy(cx) || t.opening || t.conflict.is_some() {
            return Err("Finish current operation or resolve the note conflict first");
        }
        let editor = t.e.read(cx);
        let mut records = Vec::new();
        let mut selected = None;
        let mut add = |row: usize,
                       origin: &str,
                       line: usize,
                       media: &vault::MediaEmbed,
                       live: Option<Rc<Attachment>>| {
            let kind = match self.v.local_media(&media.path) {
                Some(vault::LocalMedia::Video) => "video",
                Some(vault::LocalMedia::Audio) if vault::mixed_container(&media.path) => "mixed",
                Some(vault::LocalMedia::Audio) => "audio",
                _ => return,
            };
            let (start, end) = media.time.milliseconds();
            records.push(json!({"row":row,"origin":origin,"line":line+1,"path":media.path,"kind":kind,"startMs":start,"endMs":end}));
            if a["row"] == row && a["path"] == media.path {
                selected = Some(Target {
                    row,
                    path: media.path.clone(),
                    time: media.time,
                    live,
                    editor: t.e.clone(),
                });
            }
        };
        if let Some((rows, _)) = reader {
            for (row, line) in rows.iter().enumerate() {
                if let (Some(media), Some(origin)) = (&line.media, &line.origin) {
                    add(row, &origin.path, line.source_row as usize, media, None);
                }
            }
        } else {
            if !self.workspace.live {
                return Err("Use Reading or Live Preview");
            }
            for (row, attachment) in t.media_rows(&self.v, cx)? {
                add(
                    row,
                    &t.n.path,
                    row,
                    &attachment.media,
                    Some(attachment.clone()),
                );
            }
        }
        let mode = if reader.is_some() { "reading" } else { "live" };
        let generation = reader.map(|(_, sources)| format!("{:p}", Arc::as_ptr(sources)));
        let token = digest_hex(
            &json!([
                format!("{:?}", t.e.entity_id()),
                t.n.path,
                mode,
                generation,
                digest_hex(&editor.value()),
                records
            ])
            .to_string(),
        );
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (name == "desktop_open_embed" || offset > 0 || a.get("token").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        if name == "desktop_open_embed" {
            let target = selected.ok_or(STALE)?;
            if let Some((rows, sources)) = reader {
                let origin = rows[target.row].origin.as_ref().ok_or(STALE)?;
                if !self.current_link_origin(&t.n.path, &origin.path, sources, cx) {
                    return Err(STALE);
                }
            }
            if self.audio.busy()
                && self.v.local_media(&target.path) == Some(vault::LocalMedia::Audio)
            {
                return Err("Finish recording first");
            }
            return Ok(ResultPage::Open(target));
        }
        let total = records.len();
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let (items, next) = record_page(
            a,
            offset,
            total,
            records.into_iter().skip(offset).take(limit),
        )?;
        Ok(ResultPage::List(
            json!({"note":t.n.path,"mode":mode,"token":token,"items":items,"total":total,"nextOffset":next}),
        ))
    }

    pub(crate) fn mcp_embeds(
        &mut self,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        let t = self
            .tabs
            .get(self.active)
            .filter(|_| !self.special_view() && self.graph.is_none())
            .ok_or("Focus a Markdown note first")?;
        let reader = if self.preview() {
            if !self.embeds.media_ready(t, cx) {
                return Err("Wait for the reader to refresh");
            }
            Some((self.page.as_slice(), &self.embeds.sources))
        } else {
            None
        };
        let target = match self.media_catalog(t, reader, name, a, cx)? {
            ResultPage::List(page) => return Ok(page),
            ResultPage::Open(target) => target,
        };
        let pane = PaneTarget::Active;
        let anchor = if let Some(attachment) = target.live {
            if !attachment.valid(self, pane, cx) {
                return Err("Move the caret outside the embed and refresh Live Preview");
            }
            attachment.reveal(&target.editor, cx);
            web::Anchor::editor(pane, target.row, attachment)
        } else {
            Self::reveal_reading_row(&mut self.page, target.row);
            t.reading_scroll.scroll_to_top_of_item(target.row);
            web::Anchor::new(self, pane, target.row).ok_or(STALE)?
        };
        if self.v.local_media(&target.path) == Some(vault::LocalMedia::Video) {
            self.play_inline(anchor, target.path, target.time, w, cx);
        } else if self.audio.current(&target.path, target.time) {
            self.audio.move_inline_playback(anchor);
        } else {
            self.play_audio(Ok(target.path), target.time, Some(anchor), w, cx)
                .map_err(|_| "Audio unavailable")?;
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
