use super::*;
use crate::search_panel::{SearchOpen, SearchPlace};
use card::Destination;

impl Destination {
    pub(super) fn supports_place(&self, d: &Desk, place: SearchOpen) -> bool {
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
                let places = d.link_places(from, link);
                return match place {
                    SearchOpen::Duplicate => places.beside,
                    SearchOpen::Place(SearchPlace::Split { .. }) => places.split,
                    SearchOpen::WINDOW => places.window,
                    SearchOpen::Current => true,
                };
            }
            Self::Resolved(path, _)
            | Self::Target(
                PreviewTarget::File(path, _)
                | PreviewTarget::Fragment(path, _)
                | PreviewTarget::Media(path, _)
                | PreviewTarget::PdfPage(path, _)
                | PreviewTarget::BaseView(path, ..)
                | PreviewTarget::Visit { path, .. },
            ) => path,
            Self::Web { .. } => return d.workspace.web,
            Self::Tag(_) => return false,
        };
        match place {
            SearchOpen::Duplicate => d.can_open_document_tab(path),
            SearchOpen::Place(SearchPlace::Split { .. }) => d.can_split_document(path),
            SearchOpen::WINDOW => {
                d.tree_window_available(path) && !d.file_openings.contains_key(path)
            }
            SearchOpen::Current => true,
        }
    }

    pub(super) fn placed(
        self,
        d: &mut Desk,
        place: SearchOpen,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        let (path, part) = match self {
            Self::Resolved(path, part) | Self::Target(PreviewTarget::Fragment(path, part)) => {
                (path, part)
            }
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
            Self::Target(PreviewTarget::Media(path, time)) => (path, time.fragment()),
            Self::Target(PreviewTarget::File(path, _)) => (path, String::new()),
            Self::Target(PreviewTarget::BaseView(path, index, name)) => {
                if let Some(name) = &name {
                    d.v.check_base_view_name(&path, name)?;
                }
                if place == SearchOpen::Duplicate {
                    return d.base_tab_at(path, index, name, w, cx);
                }
                let index = name.is_none().then_some(index);
                if let SearchOpen::Place(SearchPlace::Split { down }) = place {
                    d.quick_file_split(&path, down, w, cx)?;
                    d.open_base_selection(path, index, name, w, cx);
                    return Ok(());
                }
                return d.launch_base_choice(path, index, name, true, w, cx);
            }
            Self::Target(PreviewTarget::Link(from, target)) => {
                let cmd = match place {
                    SearchOpen::Duplicate => Cmd::LinkBeside(from, target),
                    SearchOpen::WINDOW => Cmd::WindowLink(from, target),
                    SearchOpen::Place(SearchPlace::Split { down }) => {
                        Cmd::SplitLink(from, target, down)
                    }
                    SearchOpen::Current => Cmd::Link(from, target),
                };
                d.action(cmd, w, cx);
                return Ok(());
            }
            Self::Web { url, agent } => {
                d.open_base_web(None, url, agent, place, w, cx);
                return Ok(());
            }
            Self::Tag(_) | Self::Canvas(_) => unreachable!(),
        };
        if !d.place_base_target(None, path, part, place, w, cx) {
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
    fn place_preview_position(
        &mut self,
        path: &str,
        row: Option<u32>,
        saved: Option<(&str, usize)>,
        place: SearchOpen,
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
            Some(self.tab(self.read_note_for_tab(path)?, w, cx))
        } else {
            None
        };
        let tab = current.or(fresh.as_ref()).unwrap();
        let stale = lang.text(
            "Позиция изменилась. Обновите предпросмотр",
            "Position changed. Refresh preview",
        );
        let field = tab.e.read(cx);
        if tab.opening || tab.conflict.is_some() || field.is_composing() {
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
        let inserted = fresh.map(|tab| {
            let id = tab.e.entity_id();
            self.linked_sources.insert(id, tab);
            id
        });
        let visit = vault::Visit::At(Box::new(view));
        let result = match place {
            SearchOpen::Place(target) => self.place_note_visit(path, target, visit, w, cx),
            SearchOpen::Duplicate => self.open_linked_visit(visit, w, cx),
            SearchOpen::Current => unreachable!(),
        };
        if result.is_err()
            && let Some(id) = inserted
        {
            self.linked_sources.remove(&id);
        }
        result
    }
}
