# gpui-base 1.0.0

Source from crates.io at upstream gpui-kit commit 9c586e3a6ee147841a75aed97a33dcc8f47a870f, crates/base. Apache-2.0, see LICENSE-APACHE. CheKakObs includes the library sources and omits the separate upstream test and benchmark targets.

Local changes in src/input/base/state.rs and element.rs add an optional callback after shaping visible multiline rows. Consumers keep source byte offsets and the original buffer. The callback is absent by default. The local change in src/input/editor/lsp/inlay_hints.rs adds set_projected_elements to measure hidden spans and single-character replacements when wrapping. It shares the existing inline metrics path with LSP hints. Actual LSP hints take precedence when present.

Local changes in src/input/editor/spacers.rs and src/input/base/element.rs allow a spacer provider to measure content against text width and line height and paint below visible buffer lines. Both callbacks default to no action. The existing display map still owns wrapping, folding and cursor movement. The application supplies local images and note previews and handles source selections. Window is available for measuring wrapped text and App for painting it in the reserved area.

The committed_text accessor in src/input/base/state.rs exposes the existing pre-composition rope to linked readers until the input method commits or cancels its marked text.

The viewport_anchor and restore_viewport methods in src/input/base/state.rs preserve a source byte offset and clipped row fraction across buffer changes. The next prepaint in src/input/base/element.rs resolves them against the current display map. An explicit pixel scroll cancels pending text positioning.

CheKakObs also modifies src/input/editor/display_map/text_wrapper.rs and text_wrapper/wrap_width.rs, and adds text_wrapper/prose.rs. The wrap pass can reuse a bounded number of identical plain lines within the same font and width configuration. For large documents on Windows, the default Segoe UI face can use calibrated glyph advance intervals for fit comparisons. Only a restricted set of printable ASCII and Russian letters is eligible. Near a possible break the original native measurement is used. The existing Unicode line break search still chooses boundaries. Mixed styles, inlays and complex clusters keep their existing paths. See apps/desktop/src/smoke/hit_latency.rs for comparison with independent short buffers across widths and sizes.

For eligible plain rows prose.rs accumulates per-byte-boundary lower and upper advance sums in f64 and records scalar ends during validation. This is safe only while the table contains printable ASCII and basic Russian letters, each forming its own grapheme within that set. An unsupported scalar rejects the entire line. Unicode line breaking and native measurement of uncertain comparisons are retained. The edit checks in smoke/hit_latency.rs and smoke/wrap_edit.rs cover mapped soft boundaries, selection direction and restoration.

The local spacer extension can now build an interactive GPUI child during prepaint. It is laid out in the space reserved below a visible row and painted with the editor's clipped token children. CheKakObs uses this for embedded Bases in Live Preview.

The prose path calibrates Latin, Cyrillic and mixed rows separately on demand. In a pass, up to 128 numbered patterns of 16–512 bytes with at most 16 boundaries may reuse a layout when only ASCII digits differ in place. All ten digits share the union of their calibrated bounds. If a probe requires native measurement of any digit, the output stays specific to the original text. Two soft boundaries fit inline in a temporary MeasuredWrap. The stored LineItem representation is unchanged.

The local Windows prose calibration checks isolated and adjacent advances and longer sample runs before reducing the fit margin. Unstable advances retain the original margin, and an ambiguous fit still uses native measurement. DisplayMap::wrap_width is public so the desktop test can compare the actual live wrap offsets with independent small reference buffers at the same width.

Bulk folding now uses FoldMap::apply_initial_folds with a temporary list of requested lines. Each lookup uses binary search in the sorted candidates. Unmatched lines are discarded, and the final folded ranges are sorted once before rebuilding the projection. This affects fold_all and fold_at_level.
CheKakObs adds replace_exact_edit in input/base/state.rs to submit an exact code editor replacement as one isolated undo transaction without interactive pairing.

CheKakObs uses Unicode case-insensitive literal matching in input/editor/search.rs, retaining original byte offsets and whole-word boundaries.
The editor also exposes reveal_search_from for resuming navigation after a checked replacement.

CheKakObs adds exact selection edit preflight in input/base/state.rs and optional weak transaction keys in state.rs and undo_manager.rs. The editor can identify and replay the next marked step after a companion file edit succeeds. Dropping a history branch releases its keys.

TextDecoration.line_scale in src/input/editor/decorations.rs sets a logical line font percentage. The default retains the editor font size. The font spans shared by src/input/base/element.rs and src/input/editor/display_map/text_wrapper.rs carry that scale through soft wrapping, shaping and hit testing. For scaled lines with hidden delimiters the wrapper measures visible text with its font spans and converts breaks back to original byte offsets. Row height stays uniform.

Локальные изменения input/base/state.rs и element.rs добавляют необязательный источник цветов документа note_colors и отрисовку текущей строки по высоте раскладки независимо от видимости номеров в редакторе заметки.

Через note_colors редактор получает отдельные цвета фона и активной строки поля нумерации, текущего и остальных номеров, а также фона активной строки текста.

Для переноса строк set_projected_labels принимает непересекающиеся диапазоны исходного текста с произвольными текстовыми метками или заданной шириной векторного элемента. Сброс через set_projected_elements очищает и эти метки.

Редактор принимает через set_list_indents пробельные диапазоны с глубиной и через set_list_spacing номера строк пунктов с интервалом в пикселях. Ширина префикса участвует в переносах, формировании строки и направляющих. При изменении версии карты отображения список интервалов проецируется заново без скрытых пунктов. На него опираются раскладка, высота документа, прокрутка, курсор и привязка к тексту.

CheKakObs сохраняет в ClipboardItem размеры непустых выделений в порядке документа. clipboard_fragments проверяет число, разделители и границы UTF-8 перед восстановлением фрагментов.

После alpha.8 · Поиск в выделенных диапазонах реализован в input/editor/search.rs и search/selection_scope.rs. Приложение передаёт собственную проверку и планирование замены. При посторонней правке поиск остаётся ограниченным с пустой областью до повторного открытия.

После alpha.8 · Поиск Markdown использует search_replacement_plan на уровне состояния редактора. Панель и MCP вызывают replace_planned_matches для обычного поиска и поиска в выделении. Прочие поля ввода без обработчика сохраняют штатное поведение.

После alpha.8 · Shared search selection checks and application, preserving the primary match and opening intersecting folds for desktop and MCP.

После alpha.8 · Optional per-editor pipe input handler adapts single-line typing across sorted selections before the shared undo transaction. Contiguous IME commits via replacement without an explicit range or unmarking use the committed rope. Rejected candidates restore the original fragment inside the composition transaction. Explicit replacements and history replay bypass adaptation. Markdown parsing stays in the application.

После alpha.8 · Optional application boundary callback for body-only search. Explicit body ranges follow planned replacements, expire on unrelated edits and are recomputed when resuming from reading mode. Selection scopes remain separate.

После alpha.8 · Body scopes now recompute on text changes and hidden-prefix updates. Loss of a protected boundary suspends search. Arbitrary selection scopes can recover from one shared rope snapshot on exact equality. IME unmark synchronizes active search.

После alpha.8 · The search matcher scans UTF-8 windows of the requested rope spans. The overlap accounts for literal pattern length and Unicode simple case folding. A whole-word query also sees the neighboring characters outside the scope. Body boundary callbacks read the rope directly. Closing scoped search discards scoped matches and defers the next scan to navigation or reopening.

После alpha.8 · Read-only replacement summary based on the configured application edit plan, including changed hits, line bounds and byte counts.

После alpha.8 · Optional paint-only selection fragments for rectangular Markdown table ranges. The application supplies visible row spans. Linear text selections, IME, masked input, token presentation and multiple selections keep their standard painting. The callback leaves editing and clipboard data unchanged.

После alpha.8 · P0/P2/P4 · Для одиночного выделения явный диапазон системного ввода UTF-16 поддерживает typing_target и pipe_input. Подтверждение IME с явным диапазоном проходит проверку отмеченного текста. Команды форматирования используют replace_command_range с атомарным намерением для замены всего переданного диапазона.

После alpha.8 · P2/P4 · replace_rectangular_selection_edit сохраняет две необязательные горизонтальные координаты начального угла в атомарном шаге UndoManager. replayed_anchor_right использует только шаг последней отмены или повтора и сверяет границы и направление одиночного выделения. Метаданные освобождаются вместе с шагом истории.

После alpha.8 · laid_out_buffer_lines возвращает без копирования физические строки последней раскладки для подсветки повторов выделения в редакторе.

После alpha.8 · Input уведомляет наблюдателей при смене набора visible_buffer_lines даже при неизменных размерах редактора и невидимой каретке. Это обновляет декорации после прокрутки и свёртки.

После alpha.8 · selection_history хранит историю позиций отдельно от UndoManager. Подключается вызовом record_selection_step при наблюдении редактора. Завершение выделения мышью фиксируется при отпускании кнопки. История привязана к document_revision, версия selection_epoch используется для проверки актуальности действий меню и MCP.
