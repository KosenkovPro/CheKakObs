use super::*;
use gpui_component::{
    input::{InputHitArea, Rope},
    native_menu::NativeMenu,
};
use ropey::extra::esoterica::ropes_are_instances;
use std::ops::Range;
use vault::TableCopy;
mod paste;

#[derive(Clone, Copy, PartialEq)]
enum Change {
    Table(vault::TableAction),
    Cells(live_table::Cells),
}

#[derive(Clone, PartialEq)]
struct Target {
    id: EntityId,
    snapshot: Rope,
    selection_epoch: u64,
    range: Range<usize>,
    scope: TableCopy,
    copy: bool,
    plain: bool,
    change: Option<Change>,
}

#[derive(gpui::Action, Clone, PartialEq, Default)]
#[action(no_json, no_register)]
pub(super) struct TableCommand(Option<Target>);

impl Linked {
    pub(crate) fn table_editor(&self, d: &Desk, cx: &App) -> Option<Entity<EditorState>> {
        if !d.live_for(self.source)
            || d.mcp_dialog_open()
            || cx.has_active_drag()
            || !d
                .visible_mirrors()
                .any(|entry| std::ptr::eq(entry.as_ref(), self))
        {
            return None;
        }
        let (_, editor) = d.linked_input(self, cx).ok()?;
        Some(editor)
    }

    pub(super) fn table_clipboard(
        &self,
        d: &mut Desk,
        op: live_table::Cells,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Option<()> {
        use live_table::Cells::*;
        let editor = self.table_editor(d, cx)?;
        let field = editor.read(cx);
        if !field.focus_handle(cx).is_focused(w) || field.is_composing() {
            return None;
        }
        let range = self
            .mirror
            .borrow()
            .as_ref()?
            .styles
            .menu_range(field, None)?;
        let rectangle = formatting::whole_rectangle(field);
        if !rectangle && op != PasteBlock {
            return None;
        }
        let target = Target {
            id: editor.entity_id(),
            snapshot: field.text().clone(),
            selection_epoch: field.selection_epoch(),
            range,
            scope: TableCopy::Range,
            copy: op == CopyRange,
            plain: false,
            change: (op != CopyRange).then_some(Change::Cells(op)),
        };
        if op == PasteBlock {
            let item = live_table::clipboard(cx);
            let html_only = d.workspace.convert_html() && paste_html::html_only(item.as_ref());
            if !rectangle
                && !target.range.is_empty()
                && (!html_only
                    || vault::table_selection(
                        &target.snapshot.to_string(),
                        target.range.clone(),
                        TableCopy::Range,
                    )
                    .ok()?
                        != target.range)
            {
                return None;
            }
            // A plain sentence at a caret must never replace a whole cell.
            if !html_only {
                let clip = item.as_ref()?;
                if !rectangle
                    && clip.metadata().map(String::as_str) != Some(live_table::TABLE_CLIP)
                    && !clip.text()?.contains('\t')
                {
                    return None;
                }
            }
            if let Err(message) = self.paste_table(d, &editor, &target, op, item, w, cx) {
                d.status = message;
            }
            cx.notify();
        } else {
            self.table_command(d, &TableCommand(Some(target)), w, cx)?;
        }
        Some(())
    }

    pub(super) fn table_menu(
        &self,
        d: &Desk,
        pointer: Option<Point<Pixels>>,
        w: &mut Window,
        cx: &mut App,
    ) -> Option<()> {
        let editor = self.table_editor(d, cx)?;
        let field = editor.read(cx);
        let offset = if let Some(position) = pointer {
            let hit = field.hit_test(position)?;
            let InputHitArea::Text { offset, .. } = hit.area else {
                return None;
            };
            if hit.spacer
                || offset > field.text().len()
                || hit.row? != field.text().byte_to_line_idx(offset, ropey::LineType::LF)
            {
                return None;
            }
            Some(offset)
        } else {
            if !field.focus_handle(cx).is_focused(w) {
                return None;
            }
            None
        };
        let range = self
            .mirror
            .borrow()
            .as_ref()?
            .styles
            .menu_range(field, offset)?;
        let position = pointer.or_else(|| {
            field
                .range_to_bounds(&(range.start..range.start))
                .map(|b| b.bottom_left())
        })?;
        let lang = d.appearance.language;
        let mut menu = NativeMenu::new();
        for (scope, select, copy) in [
            (
                TableCopy::Range,
                lang.text("Выделить ячейки", "Select cells"),
                lang.text("Копировать ячейки как TSV", "Copy cells as TSV"),
            ),
            (
                TableCopy::Row,
                lang.text("Выделить строки", "Select rows"),
                lang.text("Копировать строки как TSV", "Copy rows as TSV"),
            ),
            (
                TableCopy::Column,
                lang.text("Выделить столбцы", "Select columns"),
                lang.text("Копировать столбцы как TSV", "Copy columns as TSV"),
            ),
            (
                TableCopy::Table,
                lang.text("Выделить всю таблицу", "Select table"),
                lang.text("Копировать таблицу как TSV", "Copy table as TSV"),
            ),
        ] {
            let text = match scope {
                TableCopy::Range => {
                    lang.text("Копировать текст ячеек как TSV", "Copy cell text as TSV")
                }
                TableCopy::Row => {
                    lang.text("Копировать текст строк как TSV", "Copy row text as TSV")
                }
                TableCopy::Column => lang.text(
                    "Копировать текст столбцов как TSV",
                    "Copy column text as TSV",
                ),
                TableCopy::Table => lang.text(
                    "Копировать текст всей таблицы как TSV",
                    "Copy all table text as TSV",
                ),
            };
            for (label, copy, plain) in [
                (select, false, false),
                (copy, true, false),
                (text, true, true),
            ] {
                menu = menu.menu(
                    label,
                    Box::new(TableCommand(Some(Target {
                        id: editor.entity_id(),
                        snapshot: field.text().clone(),
                        selection_epoch: field.selection_epoch(),
                        range: range.clone(),
                        scope,
                        copy,
                        plain,
                        change: None,
                    }))),
                );
            }
        }
        let mut clipboard = NativeMenu::new();
        for id in [
            "table-copy-html",
            "table-copy-row-html",
            "table-copy-column-html",
            "table-copy-all-html",
            "table-cut-cells",
            "table-paste-cells",
            "table-paste-transposed",
            "table-repeat-cells",
            "table-replace-text",
            "table-prepend-text",
            "table-append-text",
            "table-clear-cells",
        ] {
            let Some(cmd) = hotkeys::COMMANDS.iter().find(|c| c.id == id) else {
                continue;
            };
            let Cmd::Cells(op) = cmd.action() else {
                continue;
            };
            let label = cmd.label(&d.workspace, lang);
            let name = label
                .strip_prefix(lang.text("Таблица · ", "Table · "))
                .unwrap_or(&label)
                .to_owned();
            clipboard = clipboard.menu(
                name,
                Box::new(TableCommand(Some(Target {
                    id: editor.entity_id(),
                    snapshot: field.text().clone(),
                    selection_epoch: field.selection_epoch(),
                    range: range.clone(),
                    scope: TableCopy::Range,
                    copy: false,
                    plain: false,
                    change: Some(Change::Cells(op)),
                }))),
            );
        }
        menu = menu.submenu(lang.text("Правка ячеек", "Edit cells"), clipboard);
        use vault::TableAction::*;
        let mut rows = NativeMenu::new();
        let mut columns = NativeMenu::new();
        let mut format = NativeMenu::new();
        for &command in hotkeys::COMMANDS {
            let Cmd::Table(change) = command.action() else {
                continue;
            };
            let label = command.label(&d.workspace, lang);
            let name = label
                .strip_prefix(lang.text("Таблица · ", "Table · "))
                .unwrap_or(&label)
                .to_owned();
            let action = Box::new(TableCommand(Some(Target {
                id: editor.entity_id(),
                snapshot: field.text().clone(),
                selection_epoch: field.selection_epoch(),
                range: range.clone(),
                scope: TableCopy::Range,
                copy: false,
                plain: false,
                change: Some(Change::Table(change)),
            })));
            match change {
                RowAbove | RowBelow | RowUp | RowDown | DuplicateRow | AppendRow
                | ExtendRows(_) | RemoveRow | ClearRow => rows = rows.menu(name, action),
                ColumnBefore | ColumnAfter | ColumnLeft | ColumnRight | DuplicateColumn
                | ExtendColumns(_) | RemoveColumn | ClearColumn => {
                    columns = columns.menu(name, action)
                }
                AlignDefault
                | AlignLeft
                | AlignCenter
                | AlignRight
                | SortAscending
                | SortDescending
                | SortVisibleAscending
                | SortVisibleDescending
                | FillDown
                | FillUp
                | FillRight
                | FillLeft
                | CellBreak => format = format.menu(name, action),
                Transpose => menu = menu.menu(name, action),
                DeleteTable => menu = menu.separator().menu(name, action),
                _ => {}
            }
        }
        menu = menu
            .separator()
            .submenu(lang.text("Строки", "Rows"), rows)
            .submenu(lang.text("Столбцы", "Columns"), columns)
            .submenu(lang.text("Формат и сортировка", "Format and sort"), format);
        editor.update(cx, |field, cx| field.focus(w, cx));
        w.defer(cx, move |w, cx| menu.show(position, w, cx));
        Some(())
    }

    pub(super) fn table_command(
        &self,
        d: &mut Desk,
        action: &TableCommand,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> Option<()> {
        let target = action.0.as_ref()?;
        let editor = self.table_editor(d, cx)?;
        if editor.entity_id() != target.id
            || editor.read(cx).selection_epoch() != target.selection_epoch
            || editor.read(cx).is_composing()
            || !ropes_are_instances(editor.read(cx).text(), &target.snapshot)
        {
            return None;
        }
        use live_table::Cells::{PasteBlock, PasteTransposed, RepeatBlock};
        if let Some(Change::Cells(mode @ (PasteBlock | PasteTransposed | RepeatBlock))) =
            target.change
        {
            let item = live_table::clipboard(cx);
            if let Err(message) = self.paste_table(d, &editor, target, mode, item, w, cx) {
                d.status = message;
            }
            cx.notify();
            return Some(());
        }
        let src = target.snapshot.to_string();
        if let Some(Change::Cells(op)) = target.change
            && let Some(scope) = op.html_scope()
        {
            if let Err(message) = vault::copy_table_html(&src, target.range.clone(), scope)
                .and_then(|data| live_table::write_html_cells(data, cx))
            {
                d.status = message;
                cx.notify();
            }
            return Some(());
        }
        if let Some(action) = target.change {
            let original = live_table::Corner::for_span(
                editor.read(cx),
                self.table_media()?.as_ref(),
                &target.range,
                false,
            );
            let mut clipboard = None;
            let (edit, corner) = match action {
                Change::Table(op) => (
                    original.edit(&src, target.range.clone(), op),
                    original.after(op),
                ),
                Change::Cells(op) => {
                    let edit =
                        op.clipboard_edit(&src, target.range.clone(), cx)
                            .map(|(edit, copied)| {
                                clipboard = copied;
                                edit
                            });
                    (edit, Some(original))
                }
            };
            match edit {
                Ok(edit) => {
                    if !d.queue_link_table(
                        cx.weak_entity(),
                        &editor,
                        edit,
                        clipboard,
                        corner,
                        w,
                        cx,
                    ) {
                        d.status = d
                            .appearance
                            .language
                            .text("Выберите ячейки заново", "Select the cells again")
                            .into();
                    }
                }
                Err(message) => d.status = message,
            }
            cx.notify();
        } else if target.copy {
            let export = if target.plain {
                vault::copy_table_text
            } else {
                vault::copy_table_part
            };
            let text = export(&src, target.range.clone(), target.scope).ok()?;
            live_table::write_cells(text, cx);
        } else {
            let span = vault::table_selection(&src, target.range.clone(), target.scope).ok()?;
            editor.update(cx, |field, cx| {
                field.focus(w, cx);
                field.set_selected_range(span, cx);
            });
        }
        w.refresh();
        Some(())
    }
}

// A linked presentation owns a selection but never a second writable buffer.
// Validate the exact selection before transfer and the writer again afterwards.
pub(crate) struct Pending {
    source: EntityId,
    editor: EntityId,
    path: String,
    revision: String,
    snapshot: Rope,
    selections: Vec<(Range<usize>, bool)>,
    edit: vault::FormatEdit,
    source_corner: live_table::Corner,
    corner: Option<live_table::Corner>,
    clipboard: Option<String>,
    paste_ticket: Option<Arc<()>>,
}

impl Pending {
    fn current(&self, d: &Desk, link: &Linked, cx: &App) -> bool {
        if self.source != link.source || d.jump_busy(cx) || link.inline_preview(cx) != Some(true) {
            return false;
        }
        let Some(editor) = link.table_editor(d, cx) else {
            return false;
        };
        let Some(t) = d.link_source(link.source) else {
            return false;
        };
        t.n.path == self.path
            && t.n.rev == self.revision
            && !t.picture_paste.pending()
            && self
                .paste_ticket
                .as_ref()
                .is_none_or(|ticket| t.html_paste.owns(ticket))
            && t.e.read(cx).is_editable()
            && editor.entity_id() == self.editor
            && ropes_are_instances(editor.read(cx).text(), &self.snapshot)
            && editor.read(cx).selections() == self.selections
            && link.table_media().is_some_and(|media| {
                live_table::Corner::capture(editor.read(cx), &media) == self.source_corner
            })
    }

    fn apply(
        self,
        d: &mut Desk,
        window: Option<AnyWindowHandle>,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<bool> {
        let stale = "Таблица изменилась. Выберите ячейки заново";
        let tab = match window {
            Some(h) => d.window_tab(h),
            None => d.tabs.get(d.active),
        }
        .ok_or(stale)?;
        if tab.e.entity_id() != self.source
            || tab.popout != window
            || tab.opening
            || tab.conflict.is_some()
            || tab.n.path != self.path
            || tab.picture_paste.pending()
            || self
                .paste_ticket
                .as_ref()
                .is_some_and(|ticket| !tab.html_paste.owns(ticket))
            || (tab.n.rev != self.revision && !tab.local_saves.connects(&self.revision, &tab.n.rev))
            || d.v.changed(&tab.n.path, &tab.n.rev)
            || tab.e.read(cx).committed_text() != &self.snapshot
        {
            return Err(stale.into());
        }
        let editor = tab.e.clone();
        let changed = live_table::apply_directed(
            &editor,
            &self.snapshot.to_string(),
            self.edit,
            Some(&tab.live.1),
            self.corner,
            w,
            cx,
        )?;
        if let Some(ticket) = self.paste_ticket {
            d.finish_table_paste(self.source, &ticket, "table");
        }
        if let Some(text) = self.clipboard {
            live_table::write_cells(text, cx);
        }
        if changed {
            d.preview_draft(&editor, cx);
            d.checkpoint(cx);
            d.status = d
                .appearance
                .language
                .text("Таблица изменена", "Table edited")
                .into();
        }
        cx.notify();
        w.refresh();
        Ok(changed)
    }
}

impl Desk {
    pub(crate) fn prepare_link_table(
        &self,
        editor: &Entity<EditorState>,
        edit: vault::FormatEdit,
        clipboard: Option<String>,
        corner: Option<live_table::Corner>,
        cx: &App,
    ) -> Option<Pending> {
        let link = self.mirror_for(editor)?;
        let tab = self.link_source(link.source)?;
        let state = editor.read(cx);
        let pending = Pending {
            source: link.source,
            editor: editor.entity_id(),
            path: tab.n.path.clone(),
            revision: tab.n.rev.clone(),
            snapshot: state.text().clone(),
            selections: state.selections(),
            source_corner: live_table::Corner::capture(state, link.table_media()?.as_ref()),
            corner,
            edit,
            clipboard,
            paste_ticket: None,
        };
        (pending.current(self, link, cx) && pending.edit.body_only(&state.value()))
            .then_some(pending)
    }

    pub(crate) fn apply_main_link_table(
        &mut self,
        pending: Pending,
        target: PaneTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<bool> {
        if !self
            .pane_link(target)
            .is_some_and(|link| pending.current(self, link, cx))
            || !self.try_edit_main_link(target, w, cx)
        {
            return Err("Не удалось перенести редактор таблицы".into());
        }
        pending.apply(self, None, w, cx)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn queue_link_table(
        &self,
        owner: WeakEntity<Desk>,
        editor: &Entity<EditorState>,
        edit: vault::FormatEdit,
        clipboard: Option<String>,
        corner: Option<live_table::Corner>,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(pending) = self.prepare_link_table(editor, edit, clipboard, corner, cx) else {
            return false;
        };
        self.queue_prepared_table(owner, editor, pending, w, cx)
    }

    fn queue_prepared_table(
        &self,
        owner: WeakEntity<Desk>,
        editor: &Entity<EditorState>,
        pending: Pending,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(link) = self.mirror_for(editor) else {
            return false;
        };
        let h = w.window_handle();
        if self.has_window(h) {
            let Ok(pop) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
                return false;
            };
            w.defer(cx, move |w, cx| {
                let _ = pop.update(cx, |p, cx| p.apply_link_table(pending, w, cx));
            });
        } else {
            let Some(target) = [PaneTarget::Active, PaneTarget::Secondary]
                .into_iter()
                .chain(
                    self.grid
                        .branches
                        .iter()
                        .map(|(_, p)| PaneTarget::Branch(p.mirror.entity_id())),
                )
                .find(|&t| {
                    self.pane_link(t)
                        .is_some_and(|l| std::ptr::eq(l.as_ref(), link))
                })
            else {
                return false;
            };
            w.defer(cx, move |w, cx| {
                let _ = owner.update(cx, |d, cx| {
                    if let Err(message) = d.apply_main_link_table(pending, target, w, cx) {
                        d.status = message;
                        cx.notify();
                    }
                });
            });
        }
        true
    }
}

impl Popout {
    pub(crate) fn apply_link_table(
        &mut self,
        pending: Pending,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> vault::Result<bool> {
        let index = self.blank.active.ok_or("Связанная вкладка закрыта")?;
        let h = w.window_handle();
        if !self.can_transfer(cx)
            || self.search.input.read(cx).is_composing()
            || !self
                .desk
                .read_with(cx, |d, cx| {
                    d.linked_tab(h, index)
                        .is_some_and(|l| pending.current(d, &l, cx))
                })
                .unwrap_or(false)
        {
            return Err("Таблица изменилась. Выберите ячейки заново".into());
        }
        if !self.promote_link_for_action(index, pending.source, w, cx) {
            return Err("Не удалось перенести редактор таблицы".into());
        }
        let result = self
            .desk
            .update(cx, |d, cx| pending.apply(d, Some(h), w, cx))
            .unwrap_or_else(|_| Err("Окно закрыто".into()));
        self.format_error = result.as_ref().err().cloned();
        cx.notify();
        result
    }
}
