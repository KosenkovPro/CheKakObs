use super::*;
use gpui_component::{
    input::{InputHitArea, Rope},
    native_menu::NativeMenu,
};
use ropey::extra::esoterica::ropes_are_instances;
use std::ops::Range;
use vault::TableCopy;

#[derive(Clone, PartialEq)]
struct Target {
    id: EntityId,
    snapshot: Rope,
    range: Range<usize>,
    scope: TableCopy,
    copy: bool,
    change: Option<vault::TableAction>,
}

#[derive(gpui::Action, Clone, PartialEq, Default)]
#[action(no_json, no_register)]
pub(super) struct TableCommand(Option<Target>);

impl Linked {
    pub(crate) fn table_editor(&self, d: &Desk, cx: &App) -> Option<Entity<EditorState>> {
        if !d.workspace.live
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
            for (label, copy) in [(select, false), (copy, true)] {
                menu = menu.menu(
                    label,
                    Box::new(TableCommand(Some(Target {
                        id: editor.entity_id(),
                        snapshot: field.text().clone(),
                        range: range.clone(),
                        scope,
                        copy,
                        change: None,
                    }))),
                );
            }
        }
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
                range: range.clone(),
                scope: TableCopy::Range,
                copy: false,
                change: Some(change),
            })));
            match change {
                RowAbove | RowBelow | RowUp | RowDown | DuplicateRow | AppendRow
                | ExtendRows(_) | RemoveRow | ClearRow => rows = rows.menu(name, action),
                ColumnBefore | ColumnAfter | ColumnLeft | ColumnRight | DuplicateColumn
                | ExtendColumns(_) | RemoveColumn | ClearColumn => {
                    columns = columns.menu(name, action)
                }
                AlignDefault | AlignLeft | AlignCenter | AlignRight | SortAscending
                | SortDescending | CellBreak => format = format.menu(name, action),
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
            || !ropes_are_instances(editor.read(cx).text(), &target.snapshot)
        {
            return None;
        }
        let src = target.snapshot.to_string();
        if let Some(action) = target.change {
            match vault::edit_table(&src, &[(target.range.clone(), false)], action) {
                Ok(edit) => {
                    if !d.queue_link_table(cx.weak_entity(), &editor, edit, None, w, cx) {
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
            let text = vault::copy_table_part(&src, target.range.clone(), target.scope).ok()?;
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
struct Pending {
    source: EntityId,
    editor: EntityId,
    path: String,
    revision: String,
    snapshot: Rope,
    selections: Vec<(Range<usize>, bool)>,
    edit: vault::FormatEdit,
    clipboard: Option<String>,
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
            && t.e.read(cx).is_editable()
            && editor.entity_id() == self.editor
            && ropes_are_instances(editor.read(cx).text(), &self.snapshot)
            && editor.read(cx).selections() == self.selections
    }

    fn apply(
        self,
        d: &mut Desk,
        window: Option<AnyWindowHandle>,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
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
            || (tab.n.rev != self.revision && !tab.local_saves.connects(&self.revision, &tab.n.rev))
            || d.v.changed(&tab.n.path, &tab.n.rev)
            || tab.e.read(cx).committed_text() != &self.snapshot
        {
            return Err(stale.into());
        }
        let editor = tab.e.clone();
        let changed =
            live_table::apply_edit(&editor, &self.snapshot.to_string(), self.edit, w, cx)?;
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
        Ok(())
    }
}

impl Desk {
    pub(crate) fn queue_link_table(
        &self,
        owner: WeakEntity<Desk>,
        editor: &Entity<EditorState>,
        edit: vault::FormatEdit,
        clipboard: Option<String>,
        w: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(link) = self.mirror_for(editor) else {
            return false;
        };
        let Some(tab) = self.link_source(link.source) else {
            return false;
        };
        let state = editor.read(cx);
        let pending = Pending {
            source: link.source,
            editor: editor.entity_id(),
            path: tab.n.path.clone(),
            revision: tab.n.rev.clone(),
            snapshot: state.text().clone(),
            selections: state.selections(),
            edit,
            clipboard,
        };
        if !pending.current(self, link, cx) || !pending.edit.body_only(&state.value()) {
            return false;
        }
        let h = w.window_handle();
        if self.has_window(h) {
            let Ok(pop) = Root::read(w, cx).view().clone().downcast::<Popout>() else {
                return false;
            };
            w.defer(cx, move |w, cx| {
                pop.update(cx, |p, cx| p.apply_link_table(pending, w, cx))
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
                    if !d
                        .pane_link(target)
                        .is_some_and(|l| pending.current(d, l, cx))
                        || !d.try_edit_main_link(target, w, cx)
                    {
                        return;
                    }
                    if let Err(message) = pending.apply(d, None, w, cx) {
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
    fn apply_link_table(&mut self, pending: Pending, w: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.blank.active else {
            return;
        };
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
            return;
        }
        if !self.promote_link_for_action(index, pending.source, w, cx) {
            return;
        }
        self.format_error = self
            .desk
            .update(cx, |d, cx| pending.apply(d, Some(h), w, cx))
            .unwrap_or_else(|_| Err("Окно закрыто".into()))
            .err();
        cx.notify();
    }
}
