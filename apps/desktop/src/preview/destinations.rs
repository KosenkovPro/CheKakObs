use super::*;
use crate::search_panel::{SearchOpen, SearchPlace};
use card::Destination;

impl Destination {
    pub(super) fn supports_place(&self, d: &Desk, place: SearchPlace) -> bool {
        let path = match self {
            Self::Canvas(_) => {
                let Some(data) = d
                    .hover
                    .as_ref()
                    .and_then(|h| h.result.as_ref()?.as_ref().ok())
                    .filter(|data| data.canvas.is_some())
                else {
                    return false;
                };
                &data.path
            }
            Self::Target(PreviewTarget::Link(from, link)) => {
                if matches!(place, SearchPlace::Split { .. }) {
                    return d.can_split_link(from, link);
                }
                return d.link_places(from, link).window;
            }
            Self::Resolved(path, _)
            | Self::Target(
                PreviewTarget::File(path, _)
                | PreviewTarget::PdfPage(path, _)
                | PreviewTarget::BaseView(path, ..)
                | PreviewTarget::Visit { path, .. },
            ) => path,
            Self::Web { .. } => return d.workspace.web,
            Self::Tag(_) => return false,
        };
        match place {
            SearchPlace::Split { .. } => d.can_split_document(path),
            SearchPlace::Window => d.preview_file_window(path),
        }
    }

    pub(super) fn placed(
        self,
        d: &mut Desk,
        place: SearchPlace,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        let (path, part) = match self {
            Self::Resolved(path, part) => (path, part),
            Self::Target(PreviewTarget::PdfPage(path, page)) => (path, format!("#page={page}")),
            Self::Target(PreviewTarget::File(path, Some(row))) if d.v.contains_note(&path) => {
                return d.place_preview_position(&path, Some(row), None, place, w, cx);
            }
            Self::Target(PreviewTarget::Visit {
                path,
                revision,
                byte,
            }) => {
                return d.place_preview_position(
                    &path,
                    None,
                    Some((&revision, byte)),
                    place,
                    w,
                    cx,
                );
            }
            Self::Target(PreviewTarget::File(path, _)) => (path, String::new()),
            Self::Target(PreviewTarget::BaseView(path, index, name)) => {
                if let Some(name) = &name {
                    d.v.check_base_view_name(&path, name)?;
                }
                let index = name.is_none().then_some(index);
                if let SearchPlace::Split { down } = place {
                    d.quick_file_split(&path, down, w, cx)?;
                    d.open_base_selection(path, index, name, w, cx);
                    return Ok(());
                }
                return d.launch_base_choice(path, index, name, true, w, cx);
            }
            Self::Target(PreviewTarget::Link(from, target)) => {
                let cmd = match place {
                    SearchPlace::Window => Cmd::WindowLink(from, target),
                    SearchPlace::Split { .. } => Cmd::SplitLink(from, target),
                };
                d.action(cmd, w, cx);
                return Ok(());
            }
            Self::Web { url, agent } => {
                d.open_base_web(None, url, agent, SearchOpen::Place(place), w, cx);
                return Ok(());
            }
            Self::Tag(_) | Self::Canvas(_) => unreachable!(),
        };
        if !d.place_base_target(None, path, part, SearchOpen::Place(place), w, cx) {
            return Err(d
                .appearance
                .language
                .text("Не удалось открыть документ", "Could not open document")
                .into());
        }
        Ok(())
    }
}

impl Desk {
    fn preview_file_window(&self, path: &str) -> bool {
        self.v.contains_note(path)
            || (!self.file_openings.contains_key(path)
                && ((self.workspace.bases && self.v.is_base(path))
                    || (self.workspace.canvas && self.v.is_board(path))
                    || self.v.local_media(path) == Some(vault::LocalMedia::Pdf)))
    }

    fn place_preview_position(
        &mut self,
        path: &str,
        row: Option<u32>,
        saved: Option<(&str, usize)>,
        place: SearchPlace,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<()> {
        let lang = self.appearance.language;
        if self.jump_busy(cx) || !self.guard_file_edit(cx) || !self.sync(w, cx) {
            return Err(lang.text("Завершите ввод", "Finish editing first").into());
        }
        let current = self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .find(|t| t.n.path == path);
        let fresh = if current.is_none() {
            Some(self.tab(self.v.read(path)?, w, cx))
        } else {
            None
        };
        let tab = current.or(fresh.as_ref()).unwrap();
        let stale = lang.text(
            "Позиция изменилась. Обновите предпросмотр",
            "Position changed. Refresh preview",
        );
        let field = tab.e.read(cx);
        if tab.opening || field.is_composing() {
            return Err(stale.into());
        }
        let text = field.text();
        let at = if let Some((revision, byte)) = saved {
            if byte > text.len()
                || !text.is_char_boundary(byte)
                || self.v.buffer_revision(&tab.n, &field.value())? != revision
            {
                return Err(stale.into());
            }
            byte
        } else {
            let line = row.ok_or(stale)? as usize;
            let lf = ropey::LineType::LF;
            if line > text.byte_to_line_idx(text.len(), lf) {
                return Err(stale.into());
            }
            text.line_to_byte_idx(line, lf)
        };
        let mut view = tab.capture_main(cx);
        view.reading = Some(false);
        view.table_anchor_right = None;
        view.selections = vec![(at, at, false)];
        view.set_text_anchor(Some((at, 0)));
        if let Some(tab) = fresh {
            self.linked_sources.insert(tab.e.entity_id(), tab);
        }
        self.place_note_visit(path, place, vault::Visit::At(Box::new(view)), w, cx)
    }
}
