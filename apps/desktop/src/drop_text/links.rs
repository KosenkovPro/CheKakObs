//! Explorer links between editors. Resolve the destination against the
//! receiving window's editor, never the source window's mouse position.
use super::*;
use gpui_component::{WindowExt as _, input::Rope};
use ropey::extra::esoterica::ropes_are_instances;

#[derive(Clone)]
pub(crate) struct CursorTarget {
    editor: EntityId,
    revision: String,
    path: String,
    buffer: Rope,
    cursor: usize,
    range: std::ops::Range<usize>,
    format: vault::LinkFormat,
}

fn tab(d: &Desk, main: AnyWindowHandle, target: AnyWindowHandle) -> Option<&Tab> {
    if main == target {
        if d.preview() || d.special_view() || d.graph.is_some() {
            return None;
        }
        d.tabs.get(d.active)
    } else {
        d.window_tab(target)
            .filter(|t| !t.reading && !d.window_slides.contains_key(&target.window_id()))
    }
}

impl CursorTarget {
    pub(crate) fn capture(
        d: &Desk,
        main: AnyWindowHandle,
        target: AnyWindowHandle,
        cx: &App,
    ) -> Option<Self> {
        let t = tab(d, main, target)?;
        let state = t.e.read(cx);
        if t.opening
            || t.conflict.is_some()
            || t.picture_paste.pending()
            || state.is_composing()
            || !state.is_editable()
            || state.selection_summary().0 != 1
            || !state.can_replace_exact_range(&(state.cursor()..state.cursor()))
        {
            return None;
        }
        Some(Self {
            editor: t.e.entity_id(),
            revision: t.n.rev.clone(),
            path: t.n.path.clone(),
            buffer: state.text().clone(),
            cursor: state.cursor(),
            range: state.selected_range(),
            format: d.workspace.links,
        })
    }

    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    pub(crate) fn insert(
        &self,
        d: &mut Desk,
        main: AnyWindowHandle,
        paths: &[String],
        embed: bool,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        let current = tab(d, main, w.window_handle()).is_some_and(|t| {
            let state = t.e.read(cx);
            t.e.entity_id() == self.editor
                && t.n.rev == self.revision
                && t.n.path == self.path
                && state.cursor() == self.cursor
                && state.selected_range() == self.range
                && state.selection_summary().0 == 1
                && ropes_are_instances(state.text(), &self.buffer)
                && d.workspace.links == self.format
        });
        if !current {
            refuse(d, cx);
            return;
        }
        apply(d, main, paths, self.cursor, embed, w, cx);
    }
}

fn refuse(d: &mut Desk, cx: &mut Context<Desk>) {
    d.status = d
        .appearance
        .language
        .text(
            "Вставка отменена. Проверьте выделение, заметку и место вставки",
            "Insertion cancelled. Check the selection, note and insertion point",
        )
        .into();
    cx.notify();
}

fn apply(
    d: &mut Desk,
    main: AnyWindowHandle,
    paths: &[String],
    offset: usize,
    embed: bool,
    w: &mut Window,
    cx: &mut Context<Desk>,
) {
    let target = w.window_handle();
    let Some(t) = tab(d, main, target) else {
        return refuse(d, cx);
    };
    if !d.workspace.files_enabled
        || w.has_active_dialog(cx)
        || d.jump_busy(cx)
        || d.mcp_dialog_open()
        || t.opening
        || t.conflict.is_some()
        || t.picture_paste.pending()
        || (target != main && !popout::selected_editor(d, w, cx, t.e.entity_id()))
        || !t.e.read(cx).can_replace_exact_range(&(offset..offset))
        || d.v.changed(&t.n.path, &t.n.rev)
    {
        return refuse(d, cx);
    }
    let editor = t.e.clone();
    let files = paths.iter().map(String::as_str).collect::<Vec<_>>();
    let edit = d.v.drop_document_links(
        &t.n.path,
        &editor.read(cx).value(),
        offset,
        &files,
        d.workspace.links,
        embed,
    );
    if edit
        .and_then(|e| d.apply_note_paste(editor, e, w, cx))
        .is_err()
    {
        refuse(d, cx);
    } else {
        w.activate_window();
    }
}

// A rejected edit over text must not fall through to moving open tabs.
pub(crate) fn across(
    desk: &WeakEntity<Desk>,
    main: AnyWindowHandle,
    (target, screen): (AnyWindowHandle, Point<Pixels>),
    embed: bool,
    paths: impl FnOnce(&Desk, &Context<Desk>) -> Option<Vec<String>>,
    cx: &mut App,
) -> bool {
    target
        .update(cx, |_, w, cx| {
            desk.update(cx, |d, cx| {
                let Some(t) = tab(d, main, target) else {
                    return false;
                };
                let Some(hit) = t.e.read(cx).hit_test(screen - w.bounds().origin) else {
                    return false;
                };
                let InputHitArea::Text { offset, .. } = hit.area else {
                    return false;
                };
                if !hit.spacer
                    && let Some(paths) = paths(d, cx)
                {
                    apply(d, main, &paths, offset, embed, w, cx);
                } else {
                    refuse(d, cx);
                }
                true
            })
            .unwrap_or(true)
        })
        .unwrap_or(true)
}
