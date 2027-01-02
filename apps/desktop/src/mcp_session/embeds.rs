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
pub(crate) struct PdfOccurrence {
    pub row: usize,
    pub target: vault::PdfTarget,
    pub slot: Option<Rc<live::pdfs::Slot>>,
    pub editor: Entity<EditorState>,
    pub action: Option<crate::pdf::CardAction>,
}
impl PdfOccurrence {
    pub fn reveal_live(&self, cx: &mut App) {
        let at = self.slot.as_ref().map_or_else(
            || {
                self.editor
                    .read(cx)
                    .text()
                    .line_to_byte_idx(self.row, ropey::LineType::LF)
            },
            |slot| slot.marker,
        );
        live::video::reveal_embed(at, &self.editor, cx);
    }
}
fn pdf_action(
    a: &Value,
    target: &vault::PdfTarget,
    count: Option<u32>,
) -> Result<Option<crate::pdf::CardAction>, &'static str> {
    use crate::pdf::CardAction::*;
    let op = a["operation"].as_str().unwrap_or("open");
    if (op == "page") != a.get("page").is_some() {
        return Err("Only page takes a page number");
    }
    Ok(Some(match op {
        "reveal" => return Ok(None),
        "open" => Step(0),
        "previous" if target.page > 1 => Step(-1),
        "next" if count.is_some_and(|n| target.page < n) => Step(1),
        "page" => {
            let n = a["page"].as_u64().ok_or("Missing page")?;
            if !count.is_some_and(|total| (1..=total as u64).contains(&n)) {
                return Err("Reveal the PDF and check its page count first");
            }
            if n == u64::from(target.page) {
                return Ok(None);
            }
            Step(
                i32::try_from(n as i64 - i64::from(target.page))
                    .map_err(|_| "Page too far away")?,
            )
        }
        "original" => Original,
        "copyLink" => Link,
        "copyEmbed" => Embed,
        _ => return Err("Check embedded PDF operation or page count"),
    }))
}

pub(crate) enum ResultPage {
    Canvas {
        row: usize,
        path: String,
        marker: Option<usize>,
    },
    Pdf(PdfOccurrence),
    List(Value),
    Open(Target),
    PreviewMedia(Target),
    Picture {
        row: usize,
        path: String,
        marker: Option<usize>,
    },
}
const STALE: &str = "Embed or document changed. Read desktop_media_embeds again.";

impl Desk {
    #[expect(
        clippy::too_many_arguments,
        reason = "Keep layout inputs separate from the state of the rendered view"
    )]
    pub(crate) fn media_catalog(
        &self,
        t: &Tab,
        surface: live::Surface<'_>,
        mirror: Option<&live::MirrorCards>,
        reader: Option<(&[vault::ReadingLine], &Arc<vault::ReadingSources>)>,
        pages: Option<&std::collections::BTreeMap<usize, vault::PdfTarget>>,
        name: &str,
        a: &Value,
        cx: &App,
    ) -> Result<ResultPage, &'static str> {
        if self.mcp_dialog_open() || self.jump_busy(cx) || t.opening || t.conflict.is_some() {
            return Err("Finish current operation or resolve the note conflict first");
        }
        let field = mirror.map_or(surface.e, |cards| &cards.editor);
        let editor = field.read(cx);
        if editor.is_composing() || t.e.read(cx).is_composing() || surface.path != t.n.path {
            return Err(STALE);
        }
        let mut records = Vec::new();
        let mut selected = None;
        let mut add = |row: usize,
                       origin: &str,
                       line: usize,
                       path: &str,
                       time: Option<vault::MediaTime>,
                       live: Option<Rc<Attachment>>,
                       marker: Option<usize>| {
            let kind = match self.v.local_media(path) {
                Some(vault::LocalMedia::Picture) if time.is_none() => "image",
                _ if time.is_none() && self.workspace.canvas && self.v.is_board(path) => "canvas",
                _ if time.is_none() => return,
                Some(vault::LocalMedia::Video) => "video",
                Some(vault::LocalMedia::Audio) if vault::mixed_container(path) => "mixed",
                Some(vault::LocalMedia::Audio) => "audio",
                _ => return,
            };
            let mut item = json!({"row":row,"origin":origin,"line":line+1,"path":path,"kind":kind});
            if let Some(time) = time {
                let (start, end) = time.milliseconds();
                item["canPreview"] = json!(self.workspace.page_preview);
                item["explicitTime"] = json!(time.is_explicit());
                item["startMs"] = json!(start);
                item["endMs"] = json!(end);
            }
            if kind == "canvas" {
                item["markerByte"] = json!(marker);
                item["canPreview"] = json!(self.workspace.page_preview);
            }
            records.push(item);
            if a["row"] == row
                && a["path"] == path
                && (a.get("markerByte").is_none()
                    || kind == "canvas" && marker.is_some_and(|at| a["markerByte"] == at))
            {
                selected = Some(match time {
                    Some(time) => ResultPage::Open(Target {
                        row,
                        path: path.to_owned(),
                        time,
                        live,
                        editor: field.clone(),
                    }),
                    None if kind == "canvas" => ResultPage::Canvas {
                        row,
                        path: path.to_owned(),
                        marker,
                    },
                    None => ResultPage::Picture {
                        row,
                        path: path.to_owned(),
                        marker,
                    },
                });
            }
        };
        if let Some((rows, _)) = reader {
            for (row, line) in rows.iter().enumerate() {
                let Some(origin) = &line.origin else { continue };
                if let Some(media) = &line.media {
                    add(
                        row,
                        &origin.path,
                        line.source_row as usize,
                        &media.path,
                        Some(media.time),
                        None,
                        None,
                    );
                }
                for pic in line.picture.iter().chain(line.canvas.iter()).chain(
                    line.spans.iter().filter_map(|(_, span)| match span {
                        vault::Inline::Picture(pic) => Some(pic),
                        _ => None,
                    }),
                ) {
                    add(
                        row,
                        &origin.path,
                        line.source_row as usize,
                        &pic.path,
                        None,
                        None,
                        None,
                    );
                }
            }
        } else {
            if !self.live_for(surface.e.entity_id()) {
                return Err("Use Reading or Live Preview");
            }
            let media = surface.media_rows(
                &self.v,
                &t.n.rev,
                mirror.map(|cards| &cards.editor),
                None,
                cx,
            )?;
            for (row, attachment) in media {
                add(
                    row,
                    &t.n.path,
                    row,
                    &attachment.media.path,
                    Some(attachment.media.time),
                    Some(attachment.clone()),
                    None,
                );
            }
            let pictures = surface.pictures_for(field, cx)?;
            for (row, marker, path) in pictures {
                add(row, &t.n.path, row, &path, None, None, Some(marker));
            }
        }
        // Preview cache entries arrive asynchronously and can be evicted during pagination.
        // Sign the occurrence and current page, then attach transient page counts.
        let mut counts = std::collections::BTreeMap::new();
        let mut add_pdf = |row: usize,
                           origin: &str,
                           line: usize,
                           target: &vault::PdfTarget,
                           initial: u32,
                           slot: Option<Rc<live::pdfs::Slot>>|
         -> Result<(), &'static str> {
            if self.v.local_media(&target.path) != Some(vault::LocalMedia::Pdf) {
                return Ok(());
            }
            let count = self.pdf.page_count(target);
            let marker = slot.as_ref().map(|s| s.marker);
            let mut item = json!({"row":row,"origin":origin,"line":line+1,"kind":"pdf","path":target.path,"page":target.page,"originalPage":initial});
            if let Some(at) = marker {
                item["markerByte"] = json!(at);
            }
            records.push(item);
            counts.insert((row, marker), count);
            if a["row"] == row
                && a["path"] == target.path
                && (a.get("markerByte").is_none() || marker.is_some_and(|at| a["markerByte"] == at))
            {
                if selected.is_some() {
                    return Err("Several PDFs match. Pass markerByte from desktop_media_embeds");
                }
                selected = Some(ResultPage::Pdf(PdfOccurrence {
                    row,
                    target: target.clone(),
                    editor: field.clone(),
                    slot,
                    action: pdf_action(a, target, count)?,
                }));
            }
            Ok(())
        };
        if let Some((rows, _)) = reader {
            for (row, line) in rows.iter().enumerate() {
                if let (Some(original), Some(origin)) = (&line.pdf, &line.origin) {
                    let target = pages.and_then(|m| m.get(&row)).unwrap_or(original);
                    add_pdf(
                        row,
                        &origin.path,
                        line.source_row as usize,
                        target,
                        line.pdf_initial.unwrap_or(original.page),
                        None,
                    )?;
                }
            }
        } else {
            let slots = mirror.map_or_else(
                || surface.live_pdf_slots(),
                live::MirrorCards::live_pdf_slots,
            );
            for slot in slots {
                if let Some(target) = slot.target()
                    && slot.valid(self, cx)
                {
                    add_pdf(
                        slot.row,
                        &t.n.path,
                        slot.row,
                        &target,
                        slot.original_page().unwrap_or(target.page),
                        Some(slot),
                    )?;
                }
            }
        }
        records.sort_by_key(|r| r["row"].as_u64());
        let mode = if reader.is_some() { "reading" } else { "live" };
        let generation = reader.map(|(_, sources)| format!("{:p}", Arc::as_ptr(sources)));
        let token = digest_hex(
            &json!([
                format!("{:?}", t.e.entity_id()),
                format!("{:?}/{}", field.entity_id(), t.n.rev),
                t.n.path,
                mode,
                generation,
                digest_hex(&editor.value()),
                records
            ])
            .to_string(),
        );
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (name == "desktop_open_embed"
            || offset > 0
            || a.get("token").is_some()
            || a.get("itemOffset").is_some())
            && a["token"] != token
        {
            return Err(STALE);
        }
        if name == "desktop_open_embed" {
            let target = selected.ok_or(STALE)?;
            if a.get("markerByte").is_some()
                && !matches!(
                    target,
                    ResultPage::Canvas {
                        marker: Some(_),
                        ..
                    } | ResultPage::Pdf(PdfOccurrence { slot: Some(_), .. })
                )
            {
                return Err("markerByte requires a visible Live Preview Canvas or PDF");
            }
            if matches!(target, ResultPage::Canvas { .. }) {
                if a["operation"] == "preview" && !self.workspace.page_preview {
                    return Err("Enable page preview first");
                }
                if a.get("page").is_some()
                    || !matches!(
                        a["operation"].as_str(),
                        None | Some("open" | "preview" | "reveal")
                    )
                {
                    return Err("Canvas supports open, reveal or preview");
                }
            } else if matches!(target, ResultPage::Open(_)) && a["operation"] == "preview" {
                if !self.workspace.page_preview || a.get("page").is_some() {
                    return Err("Enable page preview and omit page for media");
                }
            } else if !matches!(target, ResultPage::Pdf(_))
                && (a.get("page").is_some()
                    || a.get("operation").is_some() && a["operation"] != "open")
            {
                return Err("This operation requires an embedded PDF");
            }
            if let Some((rows, sources)) = reader {
                let row = a["row"].as_u64().ok_or(STALE)? as usize;
                let origin = rows[row].origin.as_ref().ok_or(STALE)?;
                if !self.current_link_origin(&t.n.path, &origin.path, sources, cx) {
                    return Err(STALE);
                }
            }
            if a["operation"] == "preview"
                && let ResultPage::Open(player) = target
            {
                return Ok(ResultPage::PreviewMedia(player));
            }
            if let ResultPage::Open(ref player) = target
                && self.audio.busy()
                && self.v.local_media(&player.path) == Some(vault::LocalMedia::Audio)
            {
                return Err("Finish recording first");
            }
            return Ok(target);
        }
        // Playback is transient. Do not invalidate pagination when a player starts.
        let (video, audio) =
            self.embed_player_rows(field.entity_id(), reader.map(|(_, sources)| sources), cx);
        for record in &mut records {
            if matches!(record["kind"].as_str(), Some("audio" | "mixed" | "video")) {
                if let Some((_, id)) = video.as_ref().filter(|(row, _)| record["row"] == *row) {
                    record["player"] = json!(id);
                }
                // Readers expose the controls at every occurrence of the playing fragment.
                let attached = if let Some((rows, _)) = reader {
                    record.get("player").is_none()
                        && record["row"]
                            .as_u64()
                            .and_then(|row| rows.get(row as usize)?.media.as_ref())
                            .is_some_and(|media| self.audio.current(&media.path, media.time))
                } else {
                    audio.is_some_and(|row| record["row"] == row)
                };
                record["audioAttached"] = json!(attached);
            }
            if record["kind"] == "pdf"
                && let Some(row) = record["row"].as_u64()
            {
                let marker = record["markerByte"].as_u64().map(|value| value as usize);
                record["pages"] = json!(counts.get(&(row as usize, marker)).copied().flatten());
            }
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
            json!({"note":t.n.path,"linked":mirror.is_some(),"mode":mode,"token":token,"items":items,"total":total,"nextOffset":next}),
        ))
    }

    pub(crate) fn mcp_embeds(
        &mut self,
        pane: PaneTarget,
        name: &str,
        a: &Value,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Reply {
        let (t, surface, reader) = if pane == PaneTarget::Active {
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
            (t, t.surface(), reader)
        } else {
            let (t, p) = self.split_note(pane, cx)?;
            let surface = self
                .live_views()
                .find(|view| view.target == pane)
                .ok_or(STALE)?;
            let reader = p
                .state
                .reading
                .then_some((p.page.as_slice(), &p.embeds.sources));
            (t, surface, reader)
        };
        let field = surface.e.clone();
        let target = match self.media_catalog(t, surface, None, reader, None, name, a, cx)? {
            ResultPage::List(page) => return Ok(page),
            ResultPage::Pdf(pdf) => {
                let host = if let Some(slot) = &pdf.slot {
                    pdf.reveal_live(cx);
                    crate::pdf::InlineHost::Editor(Rc::downgrade(slot))
                } else {
                    self.reveal_note_row(pane, pdf.row)?;
                    crate::pdf::InlineHost::Reader(
                        pane,
                        pdf.row,
                        Arc::downgrade(self.generation(pane).ok_or(STALE)?),
                    )
                };
                if let Some(action) = pdf.action {
                    host.activate(self, &pdf.target, action, w, cx)
                }
                cx.notify();
                return Ok(json!({"dispatched":true,"kind":"pdf"}));
            }
            ResultPage::Canvas { row, path, marker } => {
                if let Some(at) = marker {
                    live::video::reveal_embed(at, &field, cx);
                } else {
                    self.reveal_note_row(pane, row)?;
                }
                match a["operation"].as_str() {
                    Some("reveal") => cx.notify(),
                    Some("preview") => {
                        return self.preview_visit(
                            vault::PreviewTarget::File(path, None),
                            None,
                            w,
                            cx,
                        );
                    }
                    _ if marker.is_some()
                        && (pane == PaneTarget::Active || pane.focus(self, w, cx)) =>
                    {
                        self.action(Cmd::Open(path), w, cx)
                    }
                    _ if marker.is_none() && self.focus_reader(pane, w, cx) => {
                        self.action(Cmd::Open(path), w, cx)
                    }
                    _ => return Err(STALE),
                }
                return Ok(json!({"dispatched":true,"kind":"canvas"}));
            }
            ResultPage::Picture { row, path, marker } => {
                if self.zoom.is_some() {
                    return Err("Close the current picture first");
                }
                if let Some(marker) = marker {
                    live::video::reveal_embed(marker, &field, cx);
                } else {
                    self.reveal_note_row(pane, row)?;
                }
                self.show_picture(Some(path), w, cx);
                return Ok(json!({"dispatched":true,"kind":"image"}));
            }
            ResultPage::PreviewMedia(target) => {
                return self.preview_visit(
                    vault::PreviewTarget::Media(target.path, target.time),
                    None,
                    w,
                    cx,
                );
            }
            ResultPage::Open(target) => target,
        };
        let anchor = if let Some(attachment) = target.live {
            if !attachment.valid(self, pane, cx) {
                return Err("Move the caret outside the embed and refresh Live Preview");
            }
            attachment.reveal(&target.editor, cx);
            web::Anchor::editor(pane, target.row, attachment)
        } else {
            self.reveal_note_row(pane, target.row)?;
            web::Anchor::new(self, pane, target.row).ok_or(STALE)?
        };
        self.dispatch_media(anchor, target.path, target.time, w, cx)
    }

    pub(crate) fn dispatch_media(
        &mut self,
        anchor: web::Anchor,
        path: String,
        time: vault::MediaTime,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if self.v.local_media(&path) == Some(vault::LocalMedia::Video) {
            self.play_inline(anchor, path, time, w, cx);
        } else if self.audio.current(&path, time) {
            self.audio.move_inline_playback(anchor);
        } else {
            self.play_audio(Ok(path), time, Some(anchor), w, cx)
                .map_err(|_| "Audio unavailable")?;
        }
        cx.notify();
        Ok(json!({"dispatched":true}))
    }
}
