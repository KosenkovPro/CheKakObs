//! Native and MCP drops insert at an explicit position without replacing selection.
use super::*;
use chekakobs_drop::Payload;
use gpui_component::input::InputHitArea;
pub(crate) mod links;

pub(super) fn prepare(
    source: &str,
    at: usize,
    data: Payload,
    convert: bool,
) -> vault::Result<vault::FormatEdit> {
    if !source.is_char_boundary(at) || vault::check_body_position(source, at).is_err() {
        return Err("Выберите место в тексте ниже свойств".into());
    }
    let ranges = [(at..at, false)];
    let html = data.html.as_deref();
    let formatted = if convert
        && let Some(raw) = html
        && vault::markdown_pair_positions(source.to_owned(), std::slice::from_ref(&(at..at)))
    {
        match vault::web::html_to_markdown(raw) {
            Ok(paste) if paste.formatted || data.plain.is_none() => Some(paste),
            Err(message) if data.plain.is_none() => return Err(message),
            _ => None,
        }
    } else {
        None
    };
    let text = if let Some(paste) = &formatted {
        paste.markdown.clone()
    } else if let Some(plain) = data.plain {
        plain.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        // Linux may negotiate just one MIME type. This is a local parser;
        // the base is only used to resolve discarded link metadata.
        let doc = vault::web::reader::extract(
            "https://invalid.invalid/",
            "text/html",
            html.ok_or("Нет текста")?.as_bytes(),
        )?;
        if doc.truncated {
            return Err("Слишком большой фрагмент".into());
        }
        doc.text
    };
    if text.is_empty()
        || text.len() > 2 * chekakobs_drop::LIMIT
        || text.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\t'))
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
    {
        return Err("Проверьте размер и управляющие символы фрагмента".into());
    }
    if source.contains('|') {
        let rows = vault::markdown_rows(source);
        if vault::in_cell(&rows, at) {
            if formatted
                .as_ref()
                .is_some_and(|paste| paste.table_tsv.is_some())
            {
                return Err("Для заполнения нескольких ячеек используйте вставку таблицы".into());
            }
            return vault::paste_live_cells(source, &ranges, vault::CellPaste::Repeat(&text))?
                .ok_or_else(|| "Проверьте границы ячейки".into());
        }
        if rows.iter().any(|r| r.source.contains(&at)) {
            return Err("Перетащите текст внутрь ячейки или за пределы таблицы".into());
        }
    }
    if let Some(paste) = formatted {
        paste.note_edit(source, &ranges)
    } else {
        vault::paste_note_text(source, &ranges, &text, false)
    }
}

pub(super) fn target(
    body: Stateful<Div>,
    editor: Entity<EditorState>,
    desk: WeakEntity<Desk>,
    accent: Rgba,
) -> Stateful<Div> {
    let over = std::rc::Rc::new(std::cell::Cell::new(false));
    let visible = over.clone();
    let id = editor.entity_id();
    let main = desk.clone();
    let detached = desk.clone();
    let main_over = over.clone();
    let detached_over = over.clone();
    body.relative()
        .on_drop(move |paths: &ExternalPaths, w, cx| {
            let input = if paths.paths().is_empty() {
                let Some(data) = chekakobs_drop::take() else {
                    return;
                };
                DropInput::Text(data)
            } else {
                DropInput::External(paths)
            };
            receive(&desk, id, input, w, cx);
        })
        .on_drop(move |drag: &tree_selection::FileDrag, w, cx| {
            receive(&main, id, DropInput::Main(drag), w, cx)
        })
        .on_drop(move |drag: &popout::ExplorerDrag, w, cx| {
            receive(&detached, id, DropInput::Detached(drag), w, cx)
        })
        .drag_over::<tree_selection::FileDrag>(move |style, _, _, _| {
            main_over.set(true);
            style
        })
        .drag_over::<popout::ExplorerDrag>(move |style, _, _, _| {
            detached_over.set(true);
            style
        })
        .drag_over::<ExternalPaths>(move |style, paths, _, _| {
            over.set(paths.paths().len() <= 32);
            style
        })
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, cx| {
                    if !visible.get() || !cx.has_active_drag() {
                        return;
                    }
                    let state = editor.read(cx);
                    let Some(hit) = state.hit_test(w.mouse_position()) else {
                        return;
                    };
                    let InputHitArea::Text { offset, .. } = hit.area else {
                        return;
                    };
                    if hit.spacer || !state.can_replace_exact_range(&(offset..offset)) {
                        return;
                    }
                    if let Some(mut caret) = state.range_to_bounds(&(offset..offset)) {
                        caret.size.width = px(2.);
                        let caret = caret.intersect(&bounds);
                        if caret.size.width > px(0.) && caret.size.height > px(0.) {
                            w.paint_quad(fill(caret, accent));
                        }
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
}

enum DropInput<'a> {
    Text(Payload),
    External(&'a ExternalPaths),
    Main(&'a tree_selection::FileDrag),
    Detached(&'a popout::ExplorerDrag),
}

fn receive(
    desk: &WeakEntity<Desk>,
    id: EntityId,
    input: DropInput<'_>,
    w: &mut Window,
    cx: &mut App,
) {
    cx.stop_propagation();
    let _ = desk.update(cx, |d, cx| {
        let Some(t) = d.tabs.iter().find(|t| t.e.entity_id() == id) else {
            return;
        };
        let active = if t.popout.is_some() {
            t.in_window(w.window_handle()) && popout::selected_editor(d, w, cx, id)
        } else {
            d.tabs.get(d.active).is_some_and(|t| t.e.entity_id() == id)
                && !d.preview()
                && !d.special_view()
                && d.graph.is_none()
        };
        let state = t.e.read(cx);
        let Some(hit) = state.hit_test(w.mouse_position()) else {
            return;
        };
        let InputHitArea::Text { offset, .. } = hit.area else {
            return;
        };
        if !active
            || hit.spacer
            || d.mcp_dialog_open()
            || t.opening
            || t.conflict.is_some()
            || t.picture_paste.pending()
            || !state.can_replace_exact_range(&(offset..offset))
            || d.v.changed(&t.n.path, &t.n.rev)
        {
            d.status = d
                .appearance
                .language
                .text("Вставка здесь недоступна", "Cannot insert here")
                .into();
            cx.notify();
            return;
        }
        let editor = t.e.clone();
        let edit = match input {
            DropInput::External(paths) => {
                if paths.paths().len() > 32 {
                    d.status = d
                        .appearance
                        .language
                        .text("Выберите до 32 вложений", "Select up to 32 attachments")
                        .into();
                    cx.notify();
                    return;
                }
                let source = vault::AttachmentSources::Local(paths.paths().to_vec());
                if let Err(message) = d.start_attachment(
                    id,
                    paste_picture::Source::Files(source),
                    Some(offset),
                    w,
                    cx,
                ) {
                    d.status = message;
                    cx.notify();
                }
                return;
            }
            DropInput::Text(data) => {
                prepare(&state.value(), offset, data, d.workspace.convert_html())
            }
            drag => {
                let paths = match drag {
                    DropInput::Main(item) => item.note_paths(d, w, cx),
                    DropInput::Detached(item) => item.note_paths(d, w, cx),
                    _ => unreachable!(),
                };
                let Some(paths) = paths else {
                    d.status = d
                        .appearance
                        .language
                        .text(
                            "Обновите выделение в дереве файлов",
                            "Refresh the file selection",
                        )
                        .into();
                    cx.notify();
                    return;
                };
                let refs = paths.iter().map(String::as_str).collect::<Vec<_>>();
                d.v.drop_document_links(
                    &t.n.path,
                    &state.value(),
                    offset,
                    &refs,
                    d.workspace.links,
                    w.modifiers().alt,
                )
                .map_err(|message| {
                    d.appearance
                        .language
                        .text(&message, "Check the selected files and insertion point")
                        .to_owned()
                })
            }
        };
        if let Err(message) = edit.and_then(|e| d.apply_note_paste(editor, e, w, cx)) {
            d.status = message;
            cx.notify();
        }
    });
}
