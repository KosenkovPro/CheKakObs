use super::*;
use gpui_component::menu::PopupMenu;

#[derive(Clone)]
struct Grip {
    mirror: bool,
    model: GripMenu,
    editor: EntityId,
    revision: String,
    text: Rope,
    table: usize,
    selection: (Range<usize>, bool),
    anchor: Option<usize>,
    span: Range<usize>,
    reversed: bool,
    offset: usize,
}

impl std::ops::Deref for Grip {
    type Target = GripMenu;
    fn deref(&self) -> &GripMenu {
        &self.model
    }
}

#[derive(Clone)]
pub(crate) struct GripMenu {
    lang: vault::UiLanguage,
    column: bool,
    append: bool,
    slot: usize,
    slots: Range<usize>,
    marked: bool,
    count: usize,
    data_rows: usize,
    alignment: Option<vault::ColumnAlignment>,
}

impl GripMenu {
    pub(crate) fn new(
        lang: vault::UiLanguage,
        table: &[vault::MarkdownRow],
        column: bool,
        slot: usize,
        selected: Option<&(Range<usize>, Range<usize>)>,
    ) -> Self {
        let header = &table[0];
        let data_rows = table.len().saturating_sub(2);
        let count = if column {
            header.cells.len()
        } else {
            data_rows
        };
        let mut slots = slot..slot + 1;
        let mut marked = false;
        if let Some((ys, xs)) = selected {
            let base = header.header + 2;
            // A whole row should not turn every column into a drag block.
            if column && xs.contains(&slot) && (xs.len() < count || ys.start == header.header) {
                slots = xs.clone();
                marked = true;
            } else if !column && ys.start >= base && ys.contains(&(base + slot)) {
                slots = ys.start - base..ys.end - base;
                marked = true;
            }
        }
        let alignment = if column {
            let first = header.align[slots.start];
            header.align[slots.clone()]
                .iter()
                .all(|a| *a == first)
                .then_some(first)
        } else {
            None
        };
        Self {
            lang,
            column,
            append: false,
            slot,
            slots,
            marked,
            count,
            data_rows,
            alignment,
        }
    }

    pub(crate) fn into_append(mut self) -> Self {
        self.append = true;
        self
    }

    pub(crate) fn slots(&self) -> Range<usize> {
        self.slots.clone()
    }

    pub(crate) fn label(&self) -> String {
        if self.append {
            return if self.column {
                self.lang
                    .text("Добавить столбцы справа", "Add columns on the right")
            } else {
                self.lang.text("Добавить строки снизу", "Add rows below")
            }
            .into();
        }
        if self.slots.len() > 1 {
            let axis = if self.column {
                self.lang.text("Столбцы", "Columns")
            } else {
                self.lang.text("Строки", "Rows")
            };
            return format!("{axis} {}–{}", self.slots.start + 1, self.slots.end);
        }
        format!(
            "{} {}",
            if self.column {
                self.lang.text("Столбец", "Column")
            } else {
                self.lang.text("Строка", "Row")
            },
            self.slot + 1
        )
    }
}
impl Grip {
    fn accepts(&self, other: &Self) -> bool {
        self.mirror == other.mirror
            && self.editor == other.editor
            && self.table == other.table
            && self.column == other.column
            && self.selection == other.selection
            && !other.slots.contains(&self.slot)
            && self.revision == other.revision
            && ropes_are_instances(&self.text, &other.text)
    }
}
impl Render for Grip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .py_1()
            .px_3()
            .bg(rgb(0x513b74))
            .text_color(rgb(0xffffff))
            .child(self.label())
    }
}

fn active_editor(desk: &Desk, child: Option<AnyWindowHandle>) -> Option<&Tab> {
    if desk.review.is_some() || desk.move_progress.is_some() {
        return None;
    }
    let tab = if let Some(h) = child {
        if desk.window_slides.contains_key(&h.window_id())
            || desk
                .window_blanks
                .get(&h.window_id())
                .is_some_and(|tabs| tabs.contains(&true))
        {
            return None;
        }
        desk.window_tab(h)?
    } else {
        if desk.preview() || desk.special_view() || desk.graph.is_some() {
            return None;
        }
        desk.tabs.get(desk.active).filter(|t| t.popout.is_none())?
    };
    (desk.note_live(tab) && !tab.opening && tab.conflict.is_none()).then_some(tab)
}

/// A forward drag ends at the target, a backward drag starts there.
/// TableAction needs the first slot of the resulting block in either case.
pub(crate) fn drop_index(source: Range<usize>, target: usize, count: usize) -> Option<usize> {
    if source.is_empty() || source.end > count || target >= count || source.contains(&target) {
        return None;
    }
    Some(if target < source.start {
        target
    } else {
        target + 1 - source.len()
    })
}

fn drop_part(
    desk: &mut Desk,
    child: Option<AnyWindowHandle>,
    source: &Grip,
    target: &Grip,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> vault::Result<()> {
    if !target.accepts(source) {
        return Ok(());
    }
    let Some(to) = drop_index(source.slots.clone(), target.slot, target.count) else {
        return Ok(());
    };
    let action = if source.column {
        vault::TableAction::ColumnTo(to)
    } else {
        vault::TableAction::RowTo(to)
    };
    apply(desk, child, source, &Cmd::Table(action), w, cx)
}

pub(crate) fn fills_axis(cmd: &Cmd) -> bool {
    use vault::TableAction::*;
    matches!(cmd, Cmd::Table(FillDown | FillUp | FillRight | FillLeft))
}

fn apply(
    desk: &mut Desk,
    child: Option<AnyWindowHandle>,
    source: &Grip,
    cmd: &Cmd,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> vault::Result<()> {
    // A grip represents the entire axis. A single column used to supply
    // just a caret in its header, so there were no data cells to fill.
    let mut expanded;
    let source = if fills_axis(cmd) {
        expanded = source.clone();
        let scope = if source.column {
            vault::TableCopy::Column
        } else {
            vault::TableCopy::Row
        };
        expanded.span =
            vault::table_selection(&source.text.to_string(), source.span.clone(), scope)?;
        &expanded
    } else {
        source
    };
    if source.mirror {
        return source.apply_mirror(desk, cmd, w, cx);
    }
    let Some(t) = active_editor(desk, child) else {
        return Err("Редактор таблицы недоступен".into());
    };
    let editor = t.e.read(cx);
    if (child.is_some() && !popout::selected_editor(desk, w, cx, source.editor))
        || desk.mcp_dialog_open()
        || source.editor != t.e.entity_id()
        || t.n.rev != source.revision
        || !ropes_are_instances(editor.text(), &source.text)
        || editor.selections().as_slice() != std::slice::from_ref(&source.selection)
        || editor.is_composing()
        || !editor.is_editable()
    {
        return Err("Таблица изменилась. Повторите действие".into());
    }
    desk.table_grip_action(source.editor, &source.span, source.reversed, cmd, w, cx)
}

impl Grip {
    fn menu(
        &self,
        mut menu: PopupMenu,
        owner: &WeakEntity<Desk>,
        child: Option<AnyWindowHandle>,
        report: impl Fn(Option<String>, &mut App) + Clone + 'static,
    ) -> PopupMenu {
        menu = menu
            .min_w(px(220.))
            .max_h(px(420.))
            .scrollable(true)
            .label(self.label());
        for (title, checked, cmd) in self.items() {
            let grip = self.clone();
            let owner = owner.clone();
            let report = report.clone();
            menu = menu.item(PopupMenuItem::new(title).checked(checked).on_click(
                move |_, w, cx| {
                    if child.is_some_and(|h| h != w.window_handle()) {
                        return;
                    }
                    let _ = owner.update(cx, |desk, cx| {
                        let error = apply(desk, child, &grip, &cmd, w, cx).err();
                        if child.is_some() {
                            report(error, cx)
                        } else if let Some(message) = error {
                            desk.status = message
                        }
                        cx.notify()
                    });
                },
            ));
        }
        menu
    }
}

impl GripMenu {
    pub(crate) fn items(&self) -> Vec<(String, bool, Cmd)> {
        use vault::ColumnAlignment as Align;
        use vault::TableAction::*;
        let actions = if self.append {
            [
                (1, "Добавить 1"),
                (2, "Добавить 2"),
                (5, "Добавить 5"),
                (10, "Добавить 10"),
            ]
            .into_iter()
            .filter(|(n, _)| !self.column || self.count + n <= 64)
            .map(|(n, title)| {
                (
                    title,
                    Cmd::Table(if self.column {
                        ExtendColumns(n)
                    } else {
                        ExtendRows(n)
                    }),
                )
            })
            .collect()
        } else {
            self.part_actions()
        };
        actions
            .into_iter()
            .map(|(title, cmd)| {
                let title = if self.lang == vault::UiLanguage::En {
                    match &cmd {
                        Cmd::Table(ExtendColumns(n) | ExtendRows(n)) => format!("Add {n}"),
                        _ => hotkeys::Command::lookup(&cmd)
                            .map(|c| {
                                let label = c.title_in(self.lang);
                                label.strip_prefix("Table · ").unwrap_or(label).to_owned()
                            })
                            .unwrap_or_else(|| title.to_owned()),
                    }
                } else {
                    title.to_owned()
                };
                let checked = matches!(
                    (&cmd, self.alignment),
                    (Cmd::Table(AlignLeft), Some(Align::Left))
                        | (Cmd::Table(AlignCenter), Some(Align::Center))
                        | (Cmd::Table(AlignRight), Some(Align::Right))
                        | (Cmd::Table(AlignDefault), Some(Align::None))
                );
                let title = if fills_axis(&cmd) {
                    let scope = if self.column {
                        self.lang.text("все строки данных", "all data rows")
                    } else {
                        self.lang.text("все столбцы", "all columns")
                    };
                    format!("{title} · {scope}")
                } else {
                    title
                };
                (title, checked, cmd)
            })
            .collect()
    }

    fn part_actions(&self) -> Vec<(&'static str, Cmd)> {
        use live_table::Cells::*;
        use vault::TableAction::*;
        let multiple = self.slots.len() > 1;
        let mut actions = vec![];
        if self.column {
            if self.count < 64 {
                actions.push(("Вставить столбец слева", Cmd::Table(ColumnBefore)));
                actions.push(("Вставить столбец справа", Cmd::Table(ColumnAfter)));
            }
            if self.count + self.slots.len() <= 64 {
                actions.push((
                    if multiple {
                        "Дублировать столбцы"
                    } else {
                        "Дублировать столбец"
                    },
                    Cmd::Table(DuplicateColumn),
                ));
            }
            if self.slots.start > 0 {
                actions.push(("Переместить влево", Cmd::Table(ColumnLeft)))
            }
            if self.slots.end < self.count {
                actions.push(("Переместить вправо", Cmd::Table(ColumnRight)))
            }
            if self.data_rows > 1 {
                let (asc, desc) = if multiple {
                    ("По возрастанию слева направо", "По убыванию слева направо")
                } else {
                    ("По возрастанию", "По убыванию")
                };
                actions.push((asc, Cmd::Table(SortAscending)));
                actions.push((desc, Cmd::Table(SortDescending)));
                actions.push((
                    "Видимые значения по возрастанию",
                    Cmd::Table(SortVisibleAscending),
                ));
                actions.push((
                    "Видимые значения по убыванию",
                    Cmd::Table(SortVisibleDescending),
                ));
            }
            actions.extend([
                ("По левому краю", Cmd::Table(AlignLeft)),
                ("По центру", Cmd::Table(AlignCenter)),
                ("По правому краю", Cmd::Table(AlignRight)),
                ("Сбросить выравнивание", Cmd::Table(AlignDefault)),
                (
                    if multiple {
                        "Выделить столбцы"
                    } else {
                        "Выделить столбец"
                    },
                    Cmd::Cells(SelectColumn),
                ),
                (
                    if multiple {
                        "Копировать столбцы"
                    } else {
                        "Копировать столбец"
                    },
                    Cmd::Cells(CopyColumn),
                ),
                (
                    "Копировать текст столбцов как TSV",
                    Cmd::Cells(CopyColumnText),
                ),
                ("Копировать столбцы как HTML", Cmd::Cells(CopyColumnHtml)),
            ]);
        } else {
            actions.push(("Вставить строку выше", Cmd::Table(RowAbove)));
            actions.push(("Вставить строку ниже", Cmd::Table(RowBelow)));
            actions.push((
                if multiple {
                    "Дублировать строки"
                } else {
                    "Дублировать строку"
                },
                Cmd::Table(DuplicateRow),
            ));
            if self.slots.start > 0 {
                actions.push(("Переместить вверх", Cmd::Table(RowUp)))
            }
            if self.slots.end < self.count {
                actions.push(("Переместить вниз", Cmd::Table(RowDown)))
            }
            actions.push((
                if multiple {
                    "Выделить строки"
                } else {
                    "Выделить строку"
                },
                Cmd::Cells(SelectRow),
            ));
            actions.push((
                if multiple {
                    "Копировать строки"
                } else {
                    "Копировать строку"
                },
                Cmd::Cells(CopyRow),
            ));
            actions.push(("Копировать текст строк как TSV", Cmd::Cells(CopyRowText)));
            actions.push(("Копировать строки как HTML", Cmd::Cells(CopyRowHtml)));
        }
        if (self.column && self.data_rows > 1) || (!self.column && multiple) {
            actions.push(("Заполнить вниз", Cmd::Table(FillDown)));
            actions.push(("Заполнить вверх", Cmd::Table(FillUp)));
        }
        if self.column && multiple && self.data_rows > 0 {
            actions.push(("Заполнить вправо", Cmd::Table(FillRight)));
            actions.push(("Заполнить влево", Cmd::Table(FillLeft)));
        }
        if self.data_rows < 64 {
            actions.push(("Поменять строки и столбцы местами", Cmd::Table(Transpose)));
        }
        actions.push(("Выделить таблицу", Cmd::Cells(SelectTable)));
        actions.push(("Копировать таблицу как TSV", Cmd::Cells(CopyTable)));
        actions.push((
            "Копировать текст всей таблицы как TSV",
            Cmd::Cells(CopyTableText),
        ));
        actions.push(("Копировать всю таблицу как HTML", Cmd::Cells(CopyTableHtml)));
        if self.column {
            if self.data_rows > 0 {
                actions.push((
                    if multiple {
                        "Очистить под заголовками"
                    } else {
                        "Очистить под заголовком"
                    },
                    Cmd::Table(ClearColumn),
                ))
            }
            if self.count > self.slots.len() {
                actions.push((
                    if multiple {
                        "Удалить столбцы"
                    } else {
                        "Удалить столбец"
                    },
                    Cmd::Table(RemoveColumn),
                ))
            }
        } else {
            actions.push((
                if multiple {
                    "Очистить строки"
                } else {
                    "Очистить строку"
                },
                Cmd::Table(ClearRow),
            ));
            actions.push((
                if multiple {
                    "Удалить строки"
                } else {
                    "Удалить строку"
                },
                Cmd::Table(RemoveRow),
            ));
        }
        actions
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static POSITIONS:RefCell<Vec<(bool,usize,Point<Pixels>)>>=const{RefCell::new(Vec::new())};
}

// End-of-line stays at the projected width even for a Markdown row without
// a leading pipe, where the first glyph may be right aligned.
fn measured_row(
    state: &EditorState,
    layout: &RefCell<live_table::Layout>,
    width: Pixels,
    row: &vault::MarkdownRow,
) -> Option<(Bounds<Pixels>, Rc<[Pixels]>)> {
    let metrics = layout.borrow().rows.get(&row.source.start)?.clone();
    if width - live_table::container_inset(row, metrics.gutter) != metrics.width {
        return None;
    }
    let end = row.source.end;
    let tail = state.range_to_bounds(&(end..end))?;
    let head = state.range_to_bounds(&(row.source.start..row.source.start))?;
    if head.top() != tail.top() || head.left() < tail.left() - metrics.width - px(1.) {
        return None;
    }
    let left = tail.left() - metrics.width + metrics.gutter * 0.3;
    Some((
        Bounds::new(
            point(left, tail.top()),
            size(metrics.width - metrics.gutter, tail.size.height),
        ),
        metrics.edges,
    ))
}

type Shade = (Bounds<Pixels>, Rgba);
#[derive(Default)]
pub(super) struct GridPaint {
    surface: Option<HitboxId>,
    shades: Vec<Shade>,
    hover: Vec<(usize, Bounds<Pixels>, Rgba)>,
}

fn inner_cell(text: &Rope, cell: &Range<usize>) -> Option<Range<usize>> {
    let raw = text.try_slice(cell.clone()).ok()?.to_string();
    let inner = vault::cell_content(&raw, 0..raw.len())?;
    Some(cell.start + inner.start..cell.start + inner.end)
}

fn rectangle(
    text: &Rope,
    tables: &[vault::MarkdownRow],
    selected: &Range<usize>,
) -> Option<(Range<usize>, Range<usize>)> {
    if selected.is_empty() || tables.is_empty() {
        return None;
    }
    vault::table_rectangle_bounds(tables, selected, |cell| inner_cell(text, cell))
}

pub(super) fn typing_origin(
    text: &Rope,
    tables: &[vault::MarkdownRow],
    selected: &Range<usize>,
) -> Option<Range<usize>> {
    let (ys, xs) = rectangle(text, tables, selected)?;
    let top = tables.get(tables.partition_point(|row| row.row < ys.start))?;
    inner_cell(text, top.cells.get(xs.start)?)
}

pub(super) fn highlight(
    text: &Rope,
    tables: &[vault::MarkdownRow],
    selected: &Range<usize>,
    visible: Range<usize>,
) -> Option<Vec<Range<usize>>> {
    let bounds = rectangle(text, tables, selected)?;
    Some(vault::table_highlight_ranges(tables, &bounds, visible))
}

fn active_frame(quads: &mut Vec<Shade>, rect: Bounds<Pixels>, color: Rgba) {
    let edge = px(2.)
        .min(rect.size.width * 0.5)
        .min(rect.size.height * 0.5);
    if edge <= px(0.) {
        return;
    }
    let h = size(rect.size.width, edge);
    let v = size(edge, rect.size.height);
    quads.push((Bounds::new(rect.origin, h), color));
    quads.push((
        Bounds::new(point(rect.left(), rect.bottom() - edge), h),
        color,
    ));
    quads.push((Bounds::new(rect.origin, v), color));
    quads.push((
        Bounds::new(point(rect.right() - edge, rect.top()), v),
        color,
    ));
}

fn grid(t: &Tab, light: bool, surface: Option<HitboxId>, cx: &App) -> GridPaint {
    let state = t.e.read(cx);
    let index = t.live.0.borrow();
    let Some(s) = index
        .as_ref()
        .filter(|s| !s.tables.is_empty() && ropes_are_instances(&s.source, state.text()))
    else {
        return GridPaint::default();
    };
    grid_shades(
        state,
        &s.tables,
        &s.aligned,
        t.live.1.width(),
        t.live.1.table_anchor.right(state),
        light,
        surface,
    )
}

pub(super) fn grid_shades(
    state: &EditorState,
    tables: &[vault::MarkdownRow],
    aligned: &RefCell<live_table::Layout>,
    width: Option<Pixels>,
    anchor_right: bool,
    light: bool,
    surface: Option<HitboxId>,
) -> GridPaint {
    let mut paint = GridPaint {
        surface,
        ..Default::default()
    };
    let quads = &mut paint.shades;
    let Some(visible) = state.visible_row_range() else {
        return paint;
    };
    let selected = state.selected_range();
    let selection = if state.selections().len() == 1 && !state.is_composing() {
        rectangle(state.text(), tables, &selected).or_else(|| {
            vault::table_selection_bounds(tables, &selected)
                .filter(|(ys, xs)| ys.len() == 1 && xs.len() == 1)
        })
    } else {
        None
    };
    let active_cell = selection.as_ref().and_then(|(ys, xs)| {
        (ys.len() > 1 || xs.len() > 1).then(|| {
            (
                if state.is_selection_reversed() {
                    ys.start
                } else {
                    ys.end - 1
                },
                if anchor_right { xs.start } else { xs.end - 1 },
            )
        })
    });
    let rule = colors::color(
        light,
        "--table-border-color",
        rgba(if light { 0x75688a48 } else { 0xaca1ba50 }),
    );
    let header_rule = colors::color(light, "--table-header-border-color", rule);
    let tint_header = colors::get(light, "--table-header-background").is_none()
        && colors::get(light, "--table-background").is_none();
    let accent = colors::color(
        light,
        "--table-selection-border-color",
        rgba(if light { 0x7545c7c0 } else { 0xb298ffdc }),
    );
    let mut selection_fill = colors::color(
        light,
        "--table-selection",
        rgba(if light { 0x00757319 } else { 0x62ddcf24 }),
    );
    // This canvas is above glyphs. An opaque CSS background would hide the text.
    selection_fill.a = selection_fill
        .a
        .min(colors::TablePalette::GRID_SELECTION_ALPHA);
    let hover_enabled = surface.is_some();
    let first = tables.partition_point(|r| r.row < visible.start);
    for row in tables[first..].iter().take_while(|r| r.row < visible.end) {
        let hover = if hover_enabled && !row.divider() {
            colors::TablePalette::row(light, row).hover
        } else {
            None
        };
        let rule = if row.row == row.header {
            header_rule
        } else {
            rule
        };
        let Some((rect, edges)) = width.and_then(|w| measured_row(state, aligned, w, row)) else {
            // Preserve the editor's exact wrap points and caret mapping.
            for (column, rect) in state.row_range_fragments(row.row, &row.cells) {
                if let Some(color) = hover {
                    paint.hover.push((row.row, rect, color));
                }
                let active = !row.divider()
                    && selection.as_ref().is_some_and(|(rows, cols)| {
                        rows.contains(&row.row) && cols.contains(&column)
                    });
                let color = if active { accent } else { rule };
                if active || (tint_header && row.row == row.header) {
                    quads.push((
                        rect,
                        if active {
                            selection_fill
                        } else {
                            rgba(if light { 0x7654c510 } else { 0xc9adff12 })
                        },
                    ));
                }
                let h = size(rect.size.width, px(1.));
                let v = size(px(1.), rect.size.height);
                quads.push((Bounds::new(rect.origin, h), color));
                quads.push((
                    Bounds::new(point(rect.left(), rect.bottom() - px(1.)), h),
                    color,
                ));
                quads.push((Bounds::new(rect.origin, v), color));
                quads.push((
                    Bounds::new(point(rect.right() - px(1.), rect.top()), v),
                    color,
                ));
                if active_cell == Some((row.row, column)) {
                    active_frame(quads, rect, accent);
                }
            }
            continue;
        };
        if let Some(color) = hover {
            paint.hover.push((row.row, rect, color));
        }
        let header = row.row == row.header;
        if header {
            if tint_header {
                quads.push((rect, rgba(if light { 0x7654c510 } else { 0xc9adff12 })));
            }
            quads.push((
                Bounds::new(rect.origin, size(rect.size.width, px(1.))),
                rule,
            ));
        }
        let bottom = rect.bottom() - px(1.);
        quads.push((
            Bounds::new(point(rect.left(), bottom), size(rect.size.width, px(1.))),
            rule,
        ));
        for &edge in edges.iter() {
            let x = rect.left() + edge;
            quads.push((
                Bounds::new(point(x, rect.top()), size(px(1.), rect.size.height)),
                rule,
            ));
        }
        if let Some((rows, columns)) = &selection
            && rows.contains(&row.row)
        {
            let x = rect.left() + edges[columns.start];
            let width = edges[columns.end] - edges[columns.start];
            let h = size(width, px(1.));
            let v = size(px(1.), rect.size.height);
            if !row.divider() && (columns.len() > 1 || rows.len() > 1) {
                quads.push((
                    Bounds::new(point(x, rect.top()), size(width, rect.size.height)),
                    selection_fill,
                ));
            }
            if row.row == rows.start {
                quads.push((Bounds::new(point(x, rect.top()), h), accent));
            }
            if row.row + 1 == rows.end {
                quads.push((Bounds::new(point(x, bottom), h), accent));
            }
            quads.push((Bounds::new(point(x, rect.top()), v), accent));
            quads.push((Bounds::new(point(x + width, rect.top()), v), accent));
            if let Some((y, col)) = active_cell
                && row.row == y
            {
                let cell = Bounds::new(
                    point(rect.left() + edges[col], rect.top()),
                    size(edges[col + 1] - edges[col], rect.size.height),
                );
                active_frame(quads, cell, accent);
            }
        }
    }
    paint
}

pub(crate) fn whole_selection(
    table: &[vault::MarkdownRow],
    ys: &Range<usize>,
    xs: &Range<usize>,
    selection: &Range<usize>,
    content: impl Fn(&Range<usize>) -> Option<Range<usize>>,
) -> bool {
    let header = table[0].row;
    let first = &table[ys.start - header].cells[xs.start];
    let last = &table[ys.end - 1 - header].cells[xs.end - 1];
    content(first).is_some_and(|r| r.start == selection.start)
        && content(last).is_some_and(|r| r.end == selection.end)
}

fn collect(
    t: &Tab,
    bounds: Bounds<Pixels>,
    lang: vault::UiLanguage,
    cx: &App,
) -> Vec<(Grip, Bounds<Pixels>)> {
    let state = t.e.read(cx);
    let index = t.live.0.borrow();
    let Some(s) = index
        .as_ref()
        .filter(|s| !s.tables.is_empty() && ropes_are_instances(&s.source, state.text()))
    else {
        return Vec::new();
    };
    Grid {
        state,
        editor: t.e.entity_id(),
        tables: &s.tables,
        aligned: &s.aligned,
        width: t.live.1.width(),
        anchor_right: t.live.1.table_anchor.right(state),
    }
    .handles(bounds, &t.n.rev, lang, false)
}

pub(super) struct Grid<'a> {
    pub state: &'a EditorState,
    pub editor: EntityId,
    pub tables: &'a [vault::MarkdownRow],
    pub aligned: &'a RefCell<live_table::Layout>,
    pub width: Option<Pixels>,
    pub anchor_right: bool,
}

impl Grid<'_> {
    fn handles(
        &self,
        bounds: Bounds<Pixels>,
        revision: &str,
        lang: vault::UiLanguage,
        mirror: bool,
    ) -> Vec<(Grip, Bounds<Pixels>)> {
        let mut result = Vec::new();
        let state = self.state;
        let editor = self.editor;
        let tables = self.tables;
        let source = state.text();
        let grid_row = |r: &vault::MarkdownRow| measured_row(state, self.aligned, self.width?, r);
        let mut selections = state.selections();
        if state.is_composing() || selections.len() != 1 {
            return result;
        }
        let selection = selections.remove(0);
        let caret = selection.0.start;
        let Some(row) = tables
            .get(tables.partition_point(|r| r.source.end < caret))
            .filter(|r| r.source.start <= caret)
        else {
            return result;
        };
        let first = tables.partition_point(|r| r.header < row.header);
        let table = &tables[first..tables.partition_point(|r| r.header <= row.header)];
        let Some(visible) = state.visible_row_range() else {
            return result;
        };
        if !table[0].complete() {
            return result;
        }
        let coords = vault::table_selection_bounds(tables, &selection.0);
        // Only the two corner cells are needed to distinguish a complete
        // rectangle from an ordinary text selection. Avoid copying the note.
        let content = |cell: &Range<usize>| {
            let text = source.try_slice(cell.clone()).ok()?.to_string();
            let r = vault::cell_content(&text, 0..text.len())?;
            Some(cell.start + r.start..cell.start + r.end)
        };
        let whole = coords
            .as_ref()
            .is_some_and(|(ys, xs)| whole_selection(table, ys, xs, &selection.0, content));
        let make = |column: bool, slot: usize, offset: usize| {
            let model = GripMenu::new(lang, table, column, slot, coords.as_ref().filter(|_| whole));
            let anchor = coords.as_ref().and_then(|(ys, xs)| {
                let y = if selection.1 { ys.end - 1 } else { ys.start } - row.header;
                let x = if self.anchor_right {
                    xs.end - 1
                } else {
                    xs.start
                };
                if column {
                    Some(table[0].cells[x].start)
                } else {
                    (y >= 2).then(|| table[y].cells[0].start)
                }
            });
            let span = if model.slots.len() > 1 {
                selection.0.clone()
            } else {
                offset..offset
            };
            Grip {
                model,
                editor,
                revision: revision.to_owned(),
                mirror,
                text: source.clone(),
                table: row.header,
                selection: selection.clone(),
                anchor,
                span,
                reversed: false,
                offset,
            }
        };
        let mut add = |column: bool, slot: usize, offset: usize, rect: Bounds<Pixels>| {
            if bounds.contains(&rect.center()) {
                result.push((make(column, slot, offset), rect));
            }
        };
        // Place column handles in a blank line above the heading. Otherwise
        // use the separator line instead, leaving the heading editable.
        let header = &table[0];
        if let Some(head) = state.row_bounds(header.row)
            && let Some((left, edges)) = grid_row(header)
                .or_else(|| table.get(1).and_then(&grid_row))
                .or_else(|| {
                    table
                        .iter()
                        .take(visible.end.saturating_sub(row.header))
                        .skip(2)
                        .find_map(&grid_row)
                })
        {
            let gap = header.row > 0
                && source
                    .try_slice(
                        source.line_to_byte_idx(header.row - 1, LineType::LF)..header.source.start,
                    )
                    .is_ok_and(|s| s.chars().all(char::is_whitespace));
            let y = if gap && head.top() - px(15.) >= bounds.top() {
                head.top() - px(15.)
            } else {
                head.bottom() + px(3.)
            };
            for (j, cell) in header.cells.iter().enumerate() {
                let col = edges[j + 1] - edges[j];
                if col >= px(14.) {
                    let width = px(26.).min(col - px(2.));
                    let x = left.left() + edges[j] + (col - width) * 0.5;
                    add(
                        true,
                        j,
                        cell.start,
                        Bounds::new(point(x, y), size(width, px(14.))),
                    );
                }
            }
        } else if let Some(divider) = table.get(1) {
            // No aligned row fits. Anchor each handle on its own delimiter cell,
            // even when a wide table wraps the delimiter onto several lines.
            let mut best = vec![None::<Bounds<Pixels>>; header.cells.len()];
            for (j, rect) in state.row_range_fragments(divider.row, &divider.cells) {
                if rect.size.width >= px(12.)
                    && bounds.contains(&rect.center())
                    && best[j].is_none_or(|b| rect.size.width > b.size.width)
                {
                    best[j] = Some(rect);
                }
            }
            for (j, rect) in best.into_iter().enumerate() {
                if let Some(rect) = rect {
                    let width = rect.size.width.min(px(26.));
                    add(
                        true,
                        j,
                        header.cells[j].start,
                        Bounds::new(
                            rect.center() - point(width * 0.5, px(7.)),
                            size(width, px(14.)),
                        ),
                    );
                }
            }
        }
        for (j, r) in table
            .iter()
            .enumerate()
            .take(visible.end.saturating_sub(row.header))
            .skip(visible.start.saturating_sub(row.header).max(2))
        {
            if let Some(b) = state.range_to_bounds(&(r.source.start..r.source.start)) {
                let left = grid_row(r).map_or(b.left(), |(rect, _)| rect.left());
                let x = (left - px(18.)).max(bounds.left());
                add(
                    false,
                    j - 2,
                    r.cells[0].start,
                    Bounds::new(point(x, b.center().y - px(10.)), size(px(15.), px(20.))),
                );
            }
        }
        // Keep the add buttons off editable text. Prefer the blank line below
        // the table and the right edge of the divider. The divider is also a
        // fallback at EOF or when prose follows the table immediately.
        let last = table.last().unwrap();
        let divider = state.row_bounds(table[1].row);
        let mut offer = |column: bool, rect: Bounds<Pixels>| {
            if rect.left() < bounds.left()
                || rect.right() > bounds.right() - px(6.)
                || rect.top() < bounds.top()
                || rect.bottom() > bounds.bottom()
                || result.iter().any(|(_, r)| {
                    let overlap = rect.intersect(r);
                    overlap.size.width > px(0.) && overlap.size.height > px(0.)
                })
            {
                return false;
            }
            let at = header.cells[0].start;
            let mut grip = make(column, 0, at);
            grip.model.append = true;
            grip.span = at..at;
            result.push((grip, rect));
            true
        };
        let mut below = false;
        if let Some(bottom) = state.row_bounds(last.row) {
            let trailing = last.source.end == source.len();
            let blank = !trailing
                && source.try_slice(last.source.end + 1..).is_ok_and(|tail| {
                    tail.chars()
                        .take_while(|c| *c != '\n')
                        .all(char::is_whitespace)
                });
            if trailing || blank {
                below = offer(
                    false,
                    Bounds::new(
                        point(bottom.center().x - px(18.), bottom.bottom() + px(2.)),
                        size(px(36.), px(16.)),
                    ),
                );
            }
        }
        if let Some(strip) = divider.filter(|r| r.size.height >= px(16.)) {
            let y = strip.top() + (strip.size.height - px(16.)).min(px(2.));
            let right = strip.right().min(bounds.right() - px(6.));
            for column in [true, false] {
                if (column && header.cells.len() >= 64) || (!column && below) {
                    continue;
                }
                for step in 0..32 {
                    let delta = px(step as f32 * 4.);
                    let x = if column {
                        right - px(20.) - delta
                    } else {
                        strip.left() + delta
                    };
                    if x < strip.left() || x + px(20.) > right {
                        break;
                    }
                    if offer(column, Bounds::new(point(x, y), size(px(20.), px(16.)))) {
                        break;
                    }
                }
            }
        }
        result
    }
}

pub(crate) fn layer(id: EntityId, cx: &Context<Desk>) -> impl IntoElement {
    editor_layer(id, cx.weak_entity(), None, |_, _| {})
}

pub(crate) fn editor_layer(
    id: EntityId,
    owner: WeakEntity<Desk>,
    child: Option<AnyWindowHandle>,
    report: impl Fn(Option<String>, &mut App) + Clone + 'static,
) -> impl IntoElement {
    canvas(
        move |bounds, w, cx| {
            let Some(desk) = owner.upgrade() else {
                return (Vec::new(), GridPaint::default());
            };
            let state = desk.read(cx);
            let Some(t) = active_editor(state, child).filter(|t| t.e.entity_id() == id) else {
                return (Vec::new(), GridPaint::default());
            };
            let light = state.appearance.light;
            let surface = hover_regions::surface(light, t.live.1.has_task_boxes(), bounds, w);
            t.live.1.cards.hover_surface.set(surface);
            let shades = grid(t, light, surface, cx);
            let grips = collect(t, bounds, state.appearance.language, cx);
            #[cfg(test)]
            POSITIONS.with_borrow_mut(|v| {
                *v = grips
                    .iter()
                    .filter(|(g, _)| !g.append)
                    .map(|(g, b)| (g.column, g.slot, b.center()))
                    .collect()
            });
            let mut children = Vec::new();
            for (target, rect) in grips {
                let mut element = grip_element(target, rect, light, &owner, child, report.clone());
                element.layout_as_root(rect.size.map(AvailableSpace::Definite), w, cx);
                element.prepaint_at(rect.origin, w, cx);
                children.push(element);
            }
            (children, shades)
        },
        |bounds, (mut children, shades), w, cx| {
            paint_grid(bounds, shades, w);
            for child in &mut children {
                child.paint(w, cx)
            }
        },
    )
    .absolute()
    .inset_0()
}

pub(super) fn paint_grid(bounds: Bounds<Pixels>, paint: GridPaint, w: &mut Window) {
    let clip = bounds.intersect(&w.content_mask().bounds);
    let mut rows = hover_regions::Rows::default();
    for (row, area, _) in &paint.hover {
        rows.add(*row, area.intersect(&clip));
    }
    if let Some(current) = rows.watch(paint.surface, w) {
        for (row, area, mut color) in paint.hover {
            if row != current {
                continue;
            }
            let rect = area.intersect(&clip);
            if rect.size.width > px(0.) && rect.size.height > px(0.) {
                // The editor canvas sits above the text and below the selection outline.
                color.a = color.a.min(colors::TablePalette::GRID_HOVER_ALPHA);
                w.paint_quad(fill(rect, color));
            }
        }
    }
    for (area, color) in paint.shades {
        let clipped = area.intersect(&bounds);
        if clipped.size.width > px(0.) && clipped.size.height > px(0.) {
            w.paint_quad(fill(clipped, color));
        }
    }
}

fn handle_button(
    target: &Grip,
    rect: Bounds<Pixels>,
    light: bool,
    tip: String,
    cursor: CursorStyle,
) -> Stateful<Div> {
    let active = colors::get(light, "--table-drag-handle-background-active");
    let icon = colors::color(light, "--table-drag-handle-color-active", rgb(0xffffff));
    div()
        .id((
            if target.column {
                "drag-column"
            } else {
                "drag-row"
            },
            target.offset,
        ))
        .role(Role::Button)
        .aria_label(tip.clone())
        .flex()
        .items_center()
        .justify_center()
        .rounded_sm()
        .w(rect.size.width)
        .h(rect.size.height)
        .text_size(px(13.))
        .line_height(px(13.))
        .text_color(colors::color(
            light,
            "--table-drag-handle-color",
            rgb(if light { 0x665d76 } else { 0xb3a9c5 }),
        ))
        .bg(colors::color(
            light,
            "--table-drag-handle-background",
            rgb(if light { 0xf1eef6 } else { 0x302d38 }),
        ))
        .when(target.marked, |d| {
            d.bg(active.unwrap_or(rgb(0x6541ad))).text_color(icon)
        })
        .child(if !target.column {
            "⋮"
        } else if rect.size.width < px(21.) {
            "•"
        } else {
            "•••"
        })
        .occlude()
        .cursor(cursor)
        .hover(move |d| d.bg(active.unwrap_or(rgb(0x7654c5))).text_color(icon))
        .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx))
}

fn grip_element(
    target: Grip,
    rect: Bounds<Pixels>,
    light: bool,
    owner: &WeakEntity<Desk>,
    child: Option<AnyWindowHandle>,
    report: impl Fn(Option<String>, &mut App) + Clone + 'static,
) -> AnyElement {
    let lang = target.lang;
    let weak = owner.clone();
    let click_owner = owner.clone();
    let click_target = target.clone();
    let click_report = report.clone();
    let report = report.clone();
    let over = target.clone();
    let menu_target = target.clone();
    let menu_owner = owner.clone();
    let menu_report = report.clone();
    if target.append {
        let tip = if target.column {
            lang.text(
                "Добавить столбец справа · Правая кнопка для выбора количества",
                "Add column on the right · Right-click to choose quantity",
            )
        } else {
            lang.text(
                "Добавить строку снизу · Правая кнопка для выбора количества",
                "Add row below · Right-click to choose quantity",
            )
        };
        let button = div()
            .id((
                if target.column {
                    "append-table-column"
                } else {
                    "append-table-row"
                },
                target.table,
            ))
            .role(Role::Button)
            .aria_label(tip)
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .w(rect.size.width)
            .h(rect.size.height)
            .text_size(px(12.))
            .line_height(px(14.))
            .text_color(rgb(if light { 0x6541ad } else { 0xd1bbff }))
            .bg(colors::color(
                light,
                "--table-add-button-background",
                rgb(if light { 0xf1eef6 } else { 0x302d38 }),
            ))
            .when_some(
                colors::get(light, "--table-add-button-border-color"),
                |d, border| d.border_1().border_color(border),
            )
            .hover(|d| d.bg(rgb(0x7654c5)).text_color(rgb(0xffffff)))
            .child(if target.column { "+→" } else { "+↓" })
            .occlude()
            .cursor_pointer()
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip).build(w, cx))
            .on_click(move |_, w, cx| {
                cx.stop_propagation();
                if child.is_some_and(|h| h != w.window_handle()) {
                    return;
                }
                let cmd = Cmd::Table(if click_target.column {
                    vault::TableAction::ExtendColumns(1)
                } else {
                    vault::TableAction::ExtendRows(1)
                });
                let _ = click_owner.update(cx, |desk, cx| {
                    let error = apply(desk, child, &click_target, &cmd, w, cx).err();
                    if child.is_some() {
                        click_report(error, cx);
                    } else if let Some(message) = error {
                        desk.status = message;
                    }
                    cx.notify();
                });
            })
            .context_menu(move |menu, _, _| {
                menu_target.menu(menu, &menu_owner, child, menu_report.clone())
            })
            .into_any_element();
        return button;
    }
    let tip = format!(
        "{} · {}",
        target.label(),lang.text("Shift + щелчок расширяет выделение, перетаскивание перемещает, правая кнопка открывает меню","Shift-click to extend, drag to move, right-click for options")
    );

    handle_button(&target, rect, light, tip, CursorStyle::OpenHand)
        .on_click(move |_, w, cx| {
            cx.stop_propagation();
            if child.is_some_and(|h| h != w.window_handle()) {
                return;
            }
            // A plain click resets the anchor. Shift keeps the
            // original end fixed, including for backward ranges.
            let mut clicked = click_target.clone();
            let at = clicked.offset;
            let anchor = clicked.anchor.filter(|_| w.modifiers().shift).unwrap_or(at);
            clicked.span = anchor.min(at)..anchor.max(at);
            clicked.reversed = anchor > at;
            let cmd = Cmd::Cells(if click_target.column {
                live_table::Cells::SelectColumn
            } else {
                live_table::Cells::SelectRow
            });
            let _ = click_owner.update(cx, |desk, cx| {
                let error = apply(desk, child, &clicked, &cmd, w, cx).err();
                if child.is_some() {
                    click_report(error, cx);
                } else if let Some(message) = error {
                    desk.status = message;
                }
                cx.notify();
            });
        })
        .on_drag(target.clone(), |drag, _, _, cx| cx.new(|_| drag.clone()))
        .drag_over::<Grip>(move |d, source, _, _| {
            if !over.accepts(source) {
                return d;
            }
            let d = d
                .bg(rgb(0x7654c5))
                .text_color(rgb(0xffffff))
                .border_color(rgb(if light { 0x321f62 } else { 0xddd0ff }));
            match (source.column, over.slot < source.slots.start) {
                (true, true) => d.border_l_2(),
                (true, false) => d.border_r_2(),
                (false, true) => d.border_t_2(),
                (false, false) => d.border_b_2(),
            }
        })
        .on_drop(move |source: &Grip, w, cx| {
            cx.stop_propagation();
            if child.is_some_and(|h| h != w.window_handle()) {
                return;
            }
            if target.mirror {
                // A mirror transfer rejects active drags. Finish the drop before
                // rechecking the view, source revision and selection.
                if !target.accepts(source) {
                    return;
                }
                let (owner, source, target) = (weak.clone(), source.clone(), target.clone());
                let report = report.clone();
                w.defer(cx, move |w, cx| {
                    let _ = owner.update(cx, |desk, cx| {
                        let error = drop_part(desk, child, &source, &target, w, cx).err();
                        if child.is_some() {
                            report(error, cx);
                        } else if let Some(message) = error {
                            desk.status = message;
                        }
                        cx.notify();
                    });
                });
                return;
            }
            let _ = weak.update(cx, |desk, cx| {
                let error = drop_part(desk, child, source, &target, w, cx).err();
                if child.is_some() {
                    report(error, cx);
                } else if let Some(message) = error {
                    desk.status = message;
                }
                cx.notify();
            });
        })
        .context_menu(move |menu, _, _| {
            menu_target.menu(menu, &menu_owner, child, menu_report.clone())
        })
        .into_any_element()
}

impl Grip {
    fn apply_mirror(
        &self,
        desk: &mut Desk,
        cmd: &Cmd,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> vault::Result<()> {
        use live_table::Cells::*;
        let stale = self.lang.text(
            "Таблица изменилась. Выберите ячейки заново",
            "Table changed. Select the cells again",
        );
        let link = desk
            .visible_mirrors()
            .find(|l| l.editor().is_some_and(|e| e.entity_id() == self.editor))
            .cloned()
            .ok_or(stale)?;
        let editor = link.table_editor(desk, cx).ok_or(stale)?;
        let state = editor.read(cx);
        if !ropes_are_instances(state.text(), &self.text)
            || state.selections().as_slice() != std::slice::from_ref(&self.selection)
            || desk
                .link_source(link.source)
                .is_none_or(|t| t.n.rev != self.revision)
        {
            return Err(stale.into());
        }
        let text = self.text.to_string();
        if let Cmd::Cells(op) = cmd
            && let Some(part) = op.html_scope()
        {
            return live_table::write_html_cells(
                vault::copy_table_html(&text, self.span.clone(), part)?,
                cx,
            );
        }
        let (scope, copy) = match cmd {
            Cmd::Cells(SelectRow) => (vault::TableCopy::Row, false),
            Cmd::Cells(SelectColumn) => (vault::TableCopy::Column, false),
            Cmd::Cells(SelectTable) => (vault::TableCopy::Table, false),
            Cmd::Cells(CopyRow | CopyRowText) => (vault::TableCopy::Row, true),
            Cmd::Cells(CopyColumn | CopyColumnText) => (vault::TableCopy::Column, true),
            Cmd::Cells(CopyTable | CopyTableText) => (vault::TableCopy::Table, true),
            Cmd::Table(action) => {
                let edit =
                    vault::edit_table(&text, &[(self.span.clone(), self.reversed)], *action)?;
                if text.get(edit.range.clone()) == Some(edit.text.as_str()) {
                    return Ok(());
                }
                let media = link.table_media().ok_or(stale)?;
                let corner = live_table::Corner::for_span(state, &media, &self.span, self.reversed)
                    .after(*action);
                if !desk.queue_link_table(cx.weak_entity(), &editor, edit, None, corner, w, cx) {
                    return Err(stale.into());
                }
                return Ok(());
            }
            _ => return Err(stale.into()),
        };
        if copy {
            let export = if matches!(
                cmd,
                Cmd::Cells(CopyRowText | CopyColumnText | CopyTableText)
            ) {
                vault::copy_table_text
            } else {
                vault::copy_table_part
            };
            live_table::write_cells(export(&text, self.span.clone(), scope)?, cx);
        } else {
            let selection = vault::table_selection(&text, self.span.clone(), scope)?;
            editor.update(cx, |field, cx| {
                field.focus(w, cx);
                field.set_selected_range_with_direction(selection, self.reversed, cx);
            });
            w.refresh();
        }
        Ok(())
    }
}

impl Grid<'_> {
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(super) fn mirror_handles(
        &self,
        owner: &WeakEntity<Desk>,
        bounds: Bounds<Pixels>,
        light: bool,
        lang: vault::UiLanguage,
        revision: &str,
        child: Option<AnyWindowHandle>,
        report: impl Fn(Option<String>, &mut App) + Clone + 'static,
    ) -> Vec<(AnyElement, Bounds<Pixels>)> {
        self.handles(bounds, revision, lang, true)
            .into_iter()
            .map(|(target, rect)| {
                (
                    grip_element(target, rect, light, owner, child, report.clone()),
                    rect,
                )
            })
            .collect()
    }
}

impl Snapshot {
    // Backgrounds belong below the glyphs. The grid canvas only paints borders
    // and a translucent range marker, even when the imported fill is opaque.
    pub(super) fn style_table_cells(
        &self,
        styles: &mut Vec<TextDecoration>,
        window: &Range<usize>,
        selection: Option<&Range<usize>>,
        light: bool,
    ) -> Option<(usize, usize)> {
        if self.tables.is_empty() {
            return None;
        }
        let mut base = Vec::new();
        if [
            "--table-background",
            "--table-text-color",
            "--table-header-background",
            "--table-header-color",
            "--table-row-alt-background",
            "--table-column-alt-background",
        ]
        .iter()
        .any(|key| colors::get(light, key).is_some())
        {
            let start = self
                .tables
                .partition_point(|row| row.source.end <= window.start);
            for row in self.tables[start..]
                .iter()
                .take_while(|r| r.source.start < window.end)
            {
                if row.divider() {
                    continue;
                }
                let palette = colors::TablePalette::row(light, row);
                let mut add = |range: &Range<usize>, fill: Option<Rgba>| {
                    if palette.text.is_none() && fill.is_none() {
                        return;
                    }
                    let clipped = range.start.max(window.start)..range.end.min(window.end);
                    if !clipped.is_empty() {
                        base.push(TextDecoration::new(
                            clipped,
                            HighlightStyle {
                                color: palette.text.map(Into::into),
                                background_color: fill.map(Into::into),
                                ..Default::default()
                            },
                        ));
                    }
                };
                if palette.cell(0) == palette.cell(1) {
                    add(&row.source, palette.cell(0));
                } else {
                    for (i, cell) in row.cells.iter().enumerate() {
                        add(cell, palette.cell(i));
                    }
                }
            }
        }
        let themed = !base.is_empty();
        if themed {
            base.append(styles);
            *styles = base;
        }
        let block = selection.and_then(|sel| rectangle(&self.source, &self.tables, sel));
        let size = block.as_ref().map(|(ys, xs)| {
            let first = self.tables.partition_point(|r| r.row < ys.start);
            let divider = self.tables[first].header + 1;
            (ys.len() - usize::from(ys.contains(&divider)), xs.len())
        });
        // The viewport overlay and grid still cover large rectangles. Avoid
        // allocating an extra per-cell decoration for every off-screen row.
        if let Some((ys, xs)) = block
            && size.is_some_and(|(height, width)| height.saturating_mul(width) <= 4096)
        {
            let style = HighlightStyle {
                background_color: Some(
                    colors::color(
                        light,
                        "--table-selection",
                        rgb(if light { 0xbdedf0 } else { 0x135353 }),
                    )
                    .into(),
                ),
                underline: Some(UnderlineStyle {
                    thickness: px(2.),
                    color: Some(
                        colors::color(
                            light,
                            "--table-selection-border-color",
                            rgb(if light { 0x006a70 } else { 0x6af1d9 }),
                        )
                        .into(),
                    ),
                    wavy: false,
                }),
                ..Default::default()
            };
            styles.extend(
                self.tables[self
                    .tables
                    .partition_point(|r| r.row < ys.start || r.source.end <= window.start)..]
                    .iter()
                    .take_while(|r| r.row < ys.end && r.source.start < window.end)
                    .filter(|r| !r.divider())
                    .flat_map(|r| r.cells[xs.clone()].iter().cloned())
                    .filter(|r| !r.is_empty() && r.start < window.end && r.end > window.start)
                    .map(|r| TextDecoration::new(r, style)),
            );
        }
        if themed || size.is_some() {
            styles.sort_by_key(|s| s.range.start);
        }
        size
    }
}
