# Windows · карта интерфейса и MCP

Начальная карта Win14 по объявлениям инструментов. Для всех имён в таблице добавить префикс `desktop_`. Наличие инструмента не подтверждает полный паритет. Для изменения брать свежие токены, соблюдать режим доступа и отдельно читать результат. Предпросмотр не выполняет запись.

| Действие | Команда или инструмент | Состояние после действия |
|---|---|---|
| Изменить масштаб интерфейса | preferences_control с ключом interfaceZoomPercent или команды interface-zoom-in, interface-zoom-out, interface-zoom-reset | preferences и views.windowStates. Для видимых окон после обработки сообщений scaleFactor ≈ native.dpi / 96 × interfaceZoomPercent / 100. restoreSize и restoreOffset не зависят от этой настройки |
| Скрыть имя документа в заголовке главного окна | preferences_control с ключом mainWindowTitle | preferences и status.windowTitle без view, независимо от statusBar |
| Сверить установленный комплект Windows x64 | updates, затем update_control с token и operation=inspectInstall | updates до phase=installReport. Проверить installation.consistent, issues, windowsX64Images, licenses, candidate и справочные notFoundInSystem32 и webView2 |
| Создать или сменить хранилище, изменить список недавних папок | new_vault_control с open, openFolder, openRecent, forgetRecent, clearRecent или cancelOpening | new_vault возвращает actions и token. Для недавних хранилищ нужны reviewed=true и локальное подтверждение. Пути скрыты. После смены хранилища нужен новый сеанс |
| Прочитать действия вкладки без смены фокуса | view_menu с view из views, затем тот же view и nextOffset в offset | pin для pin_view, reveal для reveal_view, copyFormats для copy_view, compareVersions для проверки через conflicts. Для главных вкладок документов, отдельных редакторов и окон Canvas, Bases и PDF moves содержит подписи, tool и arguments из меню переноса. В отдельном редакторе before и after используют визуальный порядок вместе с пустыми вкладками. При moveBlockedReason дождаться завершения действия. Проверить merge перед объединением, после переноса заново прочитать views |
| Создать связанный вид заметки или уже связанной вкладки | link_view с view из views и target из view_menu.linkTargets. sameWindow открывает вкладку, newWindow создаёт отдельное окно | Дождаться windowPending=false в views и найти новый вид с тем же saveOwner. В главном окне исходная вкладка активируется, возможно автосохранение. Поле dispatched подтверждает только вызов |
| Открыть «Ещё действия с заметкой» | focus_view с view и moreNoteActions=true для обычной заметки главного окна, без source=true | tabMenuOpen и новый view. Сверить с tab_menu, брать token из свежего ответа |
| Найти диалог главного окна | state | dialogBlocked, dialogs с kind, read, controls и pending. В самом ответе имена полные |
| Предложить замену в активной заметке | propose_edit, dismiss_proposal для отмены с token и path | proposal с source, current и canDismiss. Принятие вручную, затем save_states. Отмена сравнения из буфера только вручную |
| Изменить открытый черновик ежедневных заметок, шаблонов, уникальной или случайной заметки, компоновщика | preferences_control с page, затем stageJournal, resolveJournal, resetJournal или saveJournal | preferences → journalForm с saved, draft, conflicts и новым token |
| Проверить возможные копии после сбоя сохранения | В списке черновиков recovery_control с replacementFolder и index, затем revealReplacement с тем же index и свежим token | recovery → replacementFolders с pending, skipped, count, index и относительным folder. Содержимое проверяется вручную |
| Просмотреть совпадения PDF и перейти к конкретному фрагменту | pdf с part=results, затем pdf_navigate с showHits, selectHit или hideHits | pdf.search для текущего index, resultsOpen и resultsOffset. Новый token получать через part=results |
| Добавить закладки из JSON | preferences_control с openReview и kind=bookmarks, затем selectReviewRow или selectReviewAll и applyReview с reviewed=true | preferences с list=review и kind=bookmarks, проверить selected, partial, issue на всех страницах и обновить token |
| Проверить URI | uri_control | uri_review |
| Выбрать строку | filter, picker_select, choose, dismiss | picker с актуальным токеном |
| Проверить шаблон | preview_template, template_back, confirm_template | picker, editor, save_states |
| Управлять раскладками | layout_control | layouts |
| Проверить вырезку | clip_control | clip, clip_rules |
| Выполнить встроенную команду | execute по ID из commands | state, commands, status |
| Переназначить клавиши | preview_shortcuts, import_shortcuts, set_shortcut | shortcuts, commands.importIds |
| Открыть настройки и сменить страницу | preferences_control | preferences, state.workspaceDefaultsOnError, state.layoutWarning |
| Изменить положение панелей | panel_control | panels, включая centerWidth |
| Найти причину блокировки панели отдельного редактора | panels с view любой вкладки окна | dialogs с kind, read и pending, composing, dragging, jumpBusy. При mainDialogBlocked читать state без view. Для чтения формы нужен view выбранной вкладки |
| Узнать команды контекстного меню Markdown | editor с view и offset=0, editor_command с token | editor.menu, activationMenu для связанного редактора, повторное чтение editor и save_states |
| Открыть «Ещё действия» главной вкладки | execute с id=menu при state.tabMenuOpen=false | tab_menu с view, token и items в порядке интерфейса |
| Нажать пункт открытого меню | execute с id из items при canExecute=true, tabMenuToken и при наличии expectedAction | state.tabMenuOpen, views и результат соответствующей команды |
| Перенести через пункт «В окно» | tab_menu_move с window из items и token | views, save_states, windowPending |
| Показать файл и скопировать ссылку с вкладки | reveal_view, copy_view по copyFormats из views | tree, copied и format |
| Закрепить или закрыть вкладки | pin_view, close_view, close_neighbors | views, closed_tabs, save_states |
| Свернуть или раскрыть ветку папки | tree_control с collapseBranch или expandBranch и путём с / в конце | tree, collapsed, pending, cursor. В отдельном окне указывать view |
| Открыть документ из дерева | tree_control с open, openDuplicate, openDown, openRight или window | tree с canOpenDuplicate, canSplit и canOpenWindow, затем views |
| Создать объект или найти в папке | tree_control с create, quickFolder или searchFolder | tree.createKinds, quick, picker, search |
| Подготовить ссылки для выбранных файлов | tree_copy_preview с path или selection=true | text, count, nextOffset и copyToken. Для absolute возвращается redacted |
| Скопировать проверенный текст | tree_control с copy и теми же token, copyToken, format и выбором | state=copied и count |
| Перенести вкладку | move_view, group_control | views, groups, tab_strip |
| Переключить чтение | set_mode | views, reading_selection, editor |
| Прокрутить редактор без смены выделения | go_to_line с token, view, viewportOnly=true, position строкой с номером от единицы, fraction от 0 до 9999 | editor и reading_selection отдают viewport.sourceTop после отрисовки |
| Разобрать конфликт | conflict_control | conflicts, save_states. В сравнении draftVerifiedAtOpen относится к моменту открытия, null означает отсутствие проверки |
| Проверить сохранность одного черновика | save_states с verifyOwner из поля owner и token предыдущего списка, без параметров страниц | verification.result. Значение current подтверждает совпадение опубликованной записи с подтверждённым вводом. Не включает кандидаты IME. Подробности в MCP.md |
| Сверить снимки и корзину | recovery_control | recovery |
| Переименовать | rename_control | rename, tree, views |
| Найти и открыть результат | search_control | search, views |
| Открыть проверенный URL из Bases | base_navigate или base_embed_control с linkAction=follow, точными linkPath и linkFragment, reviewedWeb=true, paneType=tab/right/down/window | views и web с windowPending, detached, failed и message |
| Развернуть выбранную группу из меню списка вкладок | groups, затем group_control с operation=maximize, group от 1 и token | groups.active, maximized и views.mainGroups[].visible. Для возврата operation=restore |
| Разделить вкладку сайта или видео без загрузки | page_session с view, затем тот же view, token, target, reviewed=true и operation=splitRight или splitDown при page.canSplit | groups и views, затем page_session копии. Проверить suspended и remembered |
| Переместить веб-страницу, видео или вернуть окно медиа | view_menu с view из views, затем указанный в moves инструмент move_page или window_move | views с актуальными pageGroup, window и windowPending. Для окна аудио и картинки предлагается dock |
| Изменить восстановление страницы или видео | view_menu.pageActions показывает операции. В page_session прочитать и сверить target, передать его, token, operation и reviewed=true | page_session и views. Загрузка может обратиться к сети. remember сохраняет адрес в раскладке открытым текстом. duplicate создаёт приостановленную копию |
| Прочитать меню вкладки графа главного окна | view_menu.graphMenu содержит window. Передать его в graph с part=tabMenu | items с подписью и полями control для graph_control. Добавить тот же window и token. Для соседних вкладок использовать close_neighbors |
| Добавить или изменить закладку глобального графа | graph_control с operation=bookmarkTab, window и token из graph. Пункт появляется при допустимом состоянии графа и включённых закладках | bookmarks показывает открытый редактор. Далее bookmark_control со свежим токеном. При отмене закладка не меняется |
| Перестроить граф | graph_control | graph |
| Выбрать узел холста | canvas_navigate | canvas |
| Подготовить правку холста | canvas_plan | document_review, canvas |
| Изменить отображение столбца таблицы | base_navigate с formatColumn и cellFormat или base_embed_control с operation=formatColumn, column и cellFormat | base или base_embeds с cellFormats, tableHeader.visibleColumns[].cellFormat и displayOverrides в строках |
| Сбросить форматы столбцов и разделитель в текущем представлении | base_navigate с resetDisplay=true или base_embed_control с operation=resetDisplay | base или base_embeds с customDisplay=false, csvSeparator=comma и новым token |
| Сменить разделитель CSV | base_navigate с csvSeparator=comma или semicolon, для блока base_embed_control с operation=csvComma или csvSemicolon | base или base_embeds с csvSeparator и новым token |
| Получить CSV без записи | base или base_embeds с section=csv, csvSelection или csvResults | separator, snapshot, text, nextOffset, sha256 |
| Сохранить CSV | base_navigate или base_embed_control, exportCsv для таблицы, rangeAction=exportCsv для выделения или exportResultsCsv для поиска | csvExport с separator, busy, saved, cancelled и error. Путь выбирает пользователь |
| Переключить вид базы | base_navigate | base |
| Подготовить правку базы | base_plan | document_review, base |
| Просмотреть формульные подсказки | base с section=suggestions | items, nextOffset |
| Навигация PDF, масштаб, поиск, аннотации и выделение | pdf_navigate, execute для доступных команд | pdf.commands, commands, pdf_text |
| Буфер PDF | pdf_navigate с copyClipboard, overwriteClipboard=true, путём, страницей, форматом и токеном | pdf.commands[].clipboardFormat → pdf_text, без записи через execute или choose |
| Изменить закладки | bookmark_control | bookmarks |
| Предпросмотр шаблона и подтверждение | preview_template, confirm_template | editor, save_states |
| Сохранить и изменить фрагменты CSS | preview_css_colors, apply_css_colors с operation=snippets и snippetNames либо snippetIndex, snippetRevision и snippetAction | css_colors.snippets, discardsSnippets, token предпросмотра |
| Изменить палитру CSS | preview_css_colors, apply_css_colors с source, sources по порядку или transferToken | css_colors.import, orderedSourceSha256 для списка, token предпросмотра |
| Просмотреть возможности пакетов | extensions с operation=list | capabilities, storeUrl |
| Изменить декларативный пакет | extensions, extension_control | extensions |
| Панель пакета и журнал | follow_shortcut для команды view, extension_control с detachView, dockView, closeView или clearActivity | palette, extensions с operation=view и свежим token |
| Прочитать контекстное меню тега | tags с section=menu, index и token. В подменю раскрыть items | control для tags_control с теми же token и view. После поиска читать search, после закладки bookmarks, после сворачивания tags |
| Просмотреть копирование тега или поиска без изменения буфера | tags с section=copyPreview, index, format, exact и token | preview.text и copyToken. Для копирования передать оба токена в tags_control с operation=copy и прежними параметрами |
| Прочитать меню сноски или упоминания | references с panel=footnotes, part=menu, token, index и при необходимости occurrence | control для reference_control с path, token и тем же view. После перехода читать editor и views |
| Прочитать меню исходящей ссылки | references с panel=outgoing, part=menu, token и index. Для упоминания сначала раскрыть details и передать видимый occurrence | При requiresTarget прочитать part=target, проверить адрес и добавить target к control. После reference_control сверить views и references |
| Предпросмотр отключения Canvas и Bases | settings, preview_core_plugins, preferences, layouts с pending=true | coreModule.onDisable, filesToClose, blocked, kind=canvas/base/embeddedBase |
| Проверить последствия выключения веб-просмотра | settings, preview_core_plugins, preferences | coreModule.onDisable, webPagesToClose, videos, views |
| Найти команды модуля и причину недоступности | settings, shortcuts, preferences, filterHotkeys | coreModule.shortcutFilter, category disabled, module, moduleDisabled, commandCount |
| Возврат занятых стандартных сочетаний | desktop_set_shortcut с resetTransfer или desktop_preferences_control с reviewReset и confirmReset | resetReview.owners, canReassign, resetToken, reviewed, hotkeyReset |
| Предпросмотр горячих клавиш, сопоставление неизвестной команды | preview_shortcuts и import_shortcuts с mappings, в настройках mapHotkey | shortcuts.importIds, canMap, manual, unmappedKeys, conflicts |
| Сверить две локальные папки | pair_control | pair, changedSides, plan.hiddenDeletions |
| Открыть WebDAV, Git, S3 или CheKak Sync, листать результат | pair_control · webdav, git, s3, hosted, previousPage, nextPage, back | pair · transport, commit для Git, contentEncrypted, readOnly, inventory.compared, comparison. pending, marked, preserveAs, manualTransfer, moveTo, canRestore, canRemove, operation, progress, requiresPreview, moveLinks, eligibleNotes и eligible. Адрес, авторизация и подтверждение передачи доступны только вручную |
| Подготовить сетевую очередь | pair_control · remoteMark, remoteUnmark, remotePage, remotePending, remoteClear, remoteReview | pair · queueEditable, marked, markedBytes, items, nextOffset |
| Открыть просмотр сетевой операции | pair_control · remoteTransfer, remoteMove, remotePreserve, remoteRestore, remoteRemove, back | pair · manualNetworkConfirmation, mode, action, moveCopyVerified, moveRemovalBlocked, requiresPreview. Если moveRemovalBlocked=true, назначение прерванного переноса не подтверждено и отдельное удаление недоступно. Запуск сетевых запросов и подтверждение остаются в интерфейсе |
| Экспортировать текущую заметку из меню заголовка | note_path_control, exportNote | publish, note, edition.printable, actions |
| Выбрать параметры PDF и открыть диалог сохранения | publish_control, pdfPaper, pdfLandscape, pdfMarginPreset, pdfMarginMm, pdfScalePercent, pdfBackgrounds, pdfReset, savePdfDialog | publish, edition.pdf, busy, error. Файл выбирает пользователь. Ответ dispatched не подтверждает запись |
| Подготовить HTML и открыть форму HTTPS | publish_control, publishDialog | publish, output, networkPublish, edition.serverState |
| Узнать адрес Store без открытия | commands с filter=id:store | externalUrl |

## Открытые области

Для каждой строки сопоставить доступность из главного окна, группы и отдельного окна. Указать, какие действия требуют отдельного разрешения записи. Проверить отмену диалогов, повторный запрос после смены вкладки, устаревшие токены и действия контекстных меню. Нативный выбор пути и открытие внешней ссылки требуют отдельной оценки результата. Текст ответа о запуске команды сам по себе не подтверждает завершение.


Win09 · desktop_rename публикует nameMatchCount и строки nameMatch с name, path, before, after и summaryPage. Сопоставить со страницами «Совпадения имён» при появлении третьего дубликата, переносе папки и повторном построении плана на Win19.


Win10 · Для desktop_graph сопоставить lastIndex.excluded со счётчиком исключённых заметок и холстов, lastIndex.failed со skippedFiles. При изменении правил отдельно проверить кэш и порядок выдачи узлов в основном и отдельном окнах на Win19.


Win11 · После переноса Canvas дождаться загрузки и окончания локального поиска, заново прочитать состояние desktop_canvas_find. Сопоставить область, регистр, целое слово, список и текущее совпадение. Убедиться на Win19, что токен поля из прежнего окна отклоняется.


Win12 · desktop_base_embeds поддерживает section=suggestions по row и token, включая блоки кода без собственного файла. Сопоставить результаты с desktop_base и проверить привязку страниц к блоку на Win19.


Win13 · В desktop_picker сравнить порядок, matchField, matchKind и ranges для шаблонов в основном и отдельном окнах. Для второй страницы обязателен актуальный token. Проверить на Win19.


Win03 и Win04 · При восстановлении из корзины сопоставить путь открытой заметки с lastWrite.path и отдельно проверить lastWrite.trashRecordRemoved. При false сверить предупреждение в панели с результатом обновления списка. При замене заметки между сохранением и очисткой сверить состояние конфликта и ревизию черновика в desktop_save_states с диском на синтетике.


Win06 · Фактическое положение окон доступно в desktop_views.windowStates по ключу window. Для основной области используйте main. После смены экрана дождитесь windowPending=false, перечитайте windowStates и сравните active, visible, scaleFactor, screen, restoreSize, restoreOffset и maximized с раскладкой. Для фоновых окон в предпросмотре windowPlacement указано requestActivationOnRestore=false.


Win14 · В окне вырезки desktop_clip сообщает page с нуля, pages и pageOffset первого элемента страницы. desktop_clip_control с operation=showPage, index и token переключает видимую страницу. Для чтения результата запросить desktop_clip заново и использовать pageOffset как offset. Выбор шаблона по-прежнему принимает индекс строки во всём списке.


Win14 · Контекстное меню заголовка доступно в desktop_outline с format=menu, line от единицы, свежим token и тем же view. У пунктов подменю уровня поле checked отмечает текущий уровень. Для desktop_outline_control дополните control полями path, token, view и при requiresTitle=true полем title. После bookmarkHeading прочитайте desktop_bookmarks и используйте desktop_bookmark_control. Изменения закладок требуют подтверждения в форме.


Win03 · Для связанной вкладки после закрытия исходной используйте owner с sourceClosed=true из desktop_save_states. При externalPending дождитесь обработки и получите новый token. Запросите verifyOwner, token и verifyDisk=true без пагинации. Сопоставьте verification.disk.status с baseRevision, matchesBuffer и состоянием сравнения.


Win03 · «Вернуть редактор и сравнить» из предупреждения или меню связанной вкладки соответствует desktop_conflict_control с operation=recoverLinked, path и token из desktop_conflicts. Для привязки к конкретному виду передайте также view. В desktop_save_states прежний owner должен получить sourceClosed=false. Проверьте draftVerifiedAtOpen в сравнении, затем копию либо перепривязку к найденному файлу.


Win04 · «Сохранить копию в корне» доступно в сравнении при copyInRoot=true. Передайте desktop_conflict_control с operation=keepBoth, path и свежим token. Проверьте desktop_views, desktop_save_states и notice в desktop_conflicts, если сравнение осталось открытым.


### Win09 · Неоднозначные вложения

В desktop_rename на страницах summaryPage записи nameMatch включают fileKind (note, attachment, canvas или base), path, before и after. Общее число записей даёт nameMatchCount. В documentLink флаг ambiguous означает неоднозначность. Внутри link поля alternative_before и alternative_after показывают по одному кандидату при неоднозначности соответствующей фазы. Все затронутые совпадения смотрите в nameMatch. Документы Canvas и Bases требуют ручного разбора. Проверка на Windows запланирована в Win19.


### История перенесённых документов

Записи истории Canvas и Bases содержат originPath рядом с snapshotId и label. Это путь внутри хранилища на момент создания снимка. Для сравнения и восстановления передавайте текущий путь документа и идентификатор снимка. При изменении журнала или повторном использовании старого имени перечитайте список с нулевого смещения. Поле originPath доступно и в строках открытой панели истории Canvas.


### desktop_suggestions · Полнота поиска

В готовом результате complete показывает, полностью ли просмотрены цели без усечения. skipped считает уникальные неполностью проверенные цели, incompleteHeaders — сколько из них имеют непрочитанный заголовок, firstIncompletePath — первый такой проблемный путь среди всех целей либо null. При complete=false групповая замена недоступна. После устранения проблемы обновите список и получите новый token.


Win12. Для section=suggestions в desktop_base и desktop_base_embeds передавайте formulaName для исключения прямых и косвенных обратных ссылок. Это относится также к созданию формулы, если выражения уже ссылаются на её имя. Используйте границы start и end из ответа в байтах UTF-8. Например, для свойства length замена может включать точку перед именем. Позиция cursor относится к тексту после замены.


Win13/14 · Поиск в PDF. В desktop_pdf поле search содержит expanded, caseSensitive, wholeWords, diacritics, highlightAll и optionsToken. В desktop_pdf_navigate укажите operation=setSearchOptions, path, token из search.optionsToken и хотя бы один из пяти логических параметров. Отсутствующие параметры и запрос сохраняются. После изменения условий дождитесь search.pending=false и заново прочитайте состояние. Команды pdf-search-options, pdf-match-case, pdf-whole-words, pdf-diacritics и pdf-highlight-all переключают соответствующие флаги.


Win05/07. Команда toggle-ribbon меняет видимость ленты с проверкой expectedAction по nextAction (showRibbon или hideRibbon). В desktop_ribbon_control операции showRibbon и hideRibbon принимают token из desktop_ribbon без id. Они меняют настройку оформления и видимость в текущей раскладке. Операции show и hide по-прежнему управляют отдельными кнопками. Команда focus-ribbon переводит фокус на доступную кнопку без её запуска. Из документа первой будет кнопка с entryId. Для заданной кнопки используйте focus с id. После отрисовки сверяйте shown, focusedId и position в desktop_ribbon.

В desktop_panels для основного окна left.focusWithin показывает фокус в области навигации, right.focusWithin в основной панели инспектора, right.companionFocusWithin в дополнительной панели под навигацией. Названия сторон логические, учитывайте перестановку панелей и right.docked.


### Корзина заметок

В предпросмотре desktop_recovery при доступной исходной папке restoreAsCopy=true означает, что восстановление создаст нумерованную копию даже при последующем освобождении имени. При false повторная проверка перед записью всё равно может потребовать копию. Состояние входит в token. Для явно заданного пути canCopyAs отражает предварительную проверку формы и индекса. Диск и черновики проверяются при записи. Явно выбранное имя автоматически не меняется.


### Ссылки из выдачи

Для форматов вики и Markdown при неоднозначном или отсутствующем адресе copyText равен null для всей запрошенной страницы. Поле path остаётся доступным. Для проверки конкретной строки можно запросить limit=1. При копировании всей выдачи проверяются также пути за пределами страницы. Если хотя бы одна ссылка небезопасна, команда оставляет буфер без изменений. Для URI файлов доступны заметки, Canvas, Bases, PDF и проиндексированные изображения, аудио и видео.


| Действие | Инструмент | Проверка |
|---|---|---|
| Перенести исключения из переданного app.json | desktop_preview_editor_settings и desktop_import_editor_settings с userIgnoreFilters в only либо просмотр editor в настройках | desktop_search_exclusions → saved |
| Настройки → Исключённые файлы и папки → Проверить путь | desktop_search_exclusions с rules и path | excluded и matchingRules |
| Заменить или очистить исключения | desktop_set_search_exclusions с rules, token и reviewed | Повторно запросить saved и сверить desktop_search и desktop_graph |


### Смена исключений в открытых окнах

desktop_quick возвращает excluded для ранжированных результатов. true означает, что правило поиска понизило приоритет файла. В mainStart для списка недавних без ранжирования возвращается null. После изменения правил заново запросите desktop_quick и desktop_search для нужного view и дождитесь завершения загрузки. У desktop_graph получите новый token при ready=true для каждого окна.


### Диктофон

desktop_recorder возвращает общее состояние записи для всех окон без открытия устройства. Возможные phase — idle, recording, paused, pending и saving. seconds и durationMs считают принятый звук в целых секундах и миллисекундах по одному снимку frames и sampleRate. При отсутствии записи значения равны null. inputChannels и inputFormat относятся к активному входу, включая паузу. Для ожидающего сохранения восстановленного WAV recoveredTailBytes показывает число неподтверждённых байтов после последнего сохранённого отсчёта. Ноль означает полный фрагмент, null означает отсутствие ожидающей восстановленной записи. В состоянии проигрывателя outputRate показывает частоту выхода, framesPerSecond относится к исходному файлу. origin содержит исходный путь при наличии привязки. В 1.0.1 необязательный view выбирает активный редактор главного или отдельного окна. target и targetRevision указывают возможное место вставки и сохранённую ревизию. targetEditable учитывает конфликт и незавершённый ввод. Перед вставкой приложение повторно проверяет файл. Звуковые данные не выдаются.

Проверяйте canPause и canResume вместе с desktop_commands для выбранного окна. Через desktop_execute доступны record-pause и record-resume. После команды перечитайте phase. При pending фрагмент ожидает решения пользователя. record-stop может создать вложение и вставить ссылку в выбранную заметку, record-cancel удаляет фрагмент. Команды воспроизведения независимы от паузы записи.


### Просмотр публикации

desktop_publish в режиме просмотра сайта возвращает в edition поля htmlBlake3, htmlChanged и previousOutput. Поле previousOutput принимает local для последнего локального экспорта сайта и upload для подтверждённой отправки. При отсутствии сохранённого хеша htmlChanged и previousOutput равны null. Для экспорта отдельной заметки все три поля равны null. Перед удалённой публикацией требуется отдельное сравнение с сервером.


### Canvas · действия внутри карточки

В desktop_canvas с actionsFor вложение среди текста сохраняет адрес ссылки. resolvedMedia содержит данные PDF или границы аудио и видео в миллисекундах, resolvedBase содержит path и view. У миниатюры холста действие open с типом canvas. В следующих страницах и фрагментах передавать выданный previewToken. При display.hiddenByBlock режимы modes пусты. Раскрыть соответствующий calloutFold через desktop_canvas_open и заново получить actionsFor с нулевого смещения без старого previewToken. При смене видимой раскладки токены действий пересчитываются.


### Canvas · Вложенная заметка

Для узлов text и file поле excerptCount сообщает число раскрытых фрагментов. При единственном фрагменте embeddedNote в списке узлов и previewFor сообщает его путь. В записи previewFor рядом с text находится массив excerpts. Для каждого фрагмента переданы path, target, truncated, startByte и endByte. Смещения в байтах UTF-8 относятся к полному тексту до сворачивания, правая граница исключена. В результатах поиска и действиях внутри фрагмента embeddedNote сообщает путь источника. Ссылки фрагмента разрешаются относительно этого пути. tasksFor исключает задачи фрагмента. Диапазоны preview не используются для замены в исходнике. После изменения отслеживаемого файла обновить холст и заново получить предпросмотр и действия.


### Canvas · PDF и Bases в смешанных карточках

В записи previewFor поле documents.objects описывает вложения раскрытых блоков. Для PDF возвращаются адрес страницы, область, выделение и размеры при наличии. Запись описывает целевой фрагмент, загрузку изображения она не подтверждает. Для Bases sampleKey указывает на запись documents.samples. Состояние loading сменяется на ready с полем sample либо error с сообщением. При linkOnly доступна ссылка без загруженного представления. В sample доступны путь, ревизия файла базы, название и тип представления, заголовки, показанные значения, общее число строк и столбцов и число пропусков. После изменения данных обновить previewToken. Для открытия использовать соответствующую ссылку из actionsFor.


### desktop_views · Состояние окна Windows

В windowStates[window].native поля foreground и keyboardFocus отражают состояние активного окна Windows и фокуса клавиатуры, включая дочерние элементы управления. minimized и zoomed показывают состояние Win32. Поля screenPx, workPx, framePx и clientPx содержат левую, верхнюю, правую и нижнюю границы в физических пикселях относительно виртуального рабочего стола. Координаты могут быть отрицательными. Для свёрнутого окна framePx и clientPx равны null. Состояние считывается без активации окна и не входит в идентификатор снимка вкладок. После смены дисплея заново получить desktop_views по завершении обработки событий.


### Win07/14 · Сочетания и режимы

В desktop_preview_shortcuts статус aliasConflict означает несколько выбранных исходных имён одной команды. Соседние имена указаны в aliasSources. В only передайте нужные исходные имена, включая прочие выбранные строки. Получите новый token перед desktop_import_shortcuts. Применяются только строки change.

В desktop_commands и desktop_execute доступны toggle-source-mode, read, theme-switch, theme-light, theme-dark, theme-system, follow-link-split и follow-link-window с учётом доступности в выбранном окне. Для меню заметки используйте desktop_note_path_control с операцией toggleSourceMode. Повторно запросите desktop_note_title и сравните livePreview. Значение относится к указанной группе. После перехода по ссылке проверьте целевую группу или окно в desktop_state. Проверка поведения отложена до Win19.


### Win07/08/14 · Режим редактора

desktop_status возвращает в note поля editorDefault (live или source), liveOverride (true, false или null при наследовании) и livePreview (фактический режим при редактировании). Те же поля доступны в desktop_note_title. В desktop_set_mode повторите view и передайте актуальный note.modeToken. Чтение сохраняет выбранный режим правки. Переключение через toggle-source-mode или toggleSourceMode действует в выбранной группе. Связанные вкладки только для чтения следуют режиму своего редактора. Команда default-editor-mode либо операция defaultEditorMode в desktop_note_path_control возвращает наследование. Настройка livePreview в параметрах хранилища определяет режим по умолчанию.


### Win06/08/14 · Режим и позиция в группе

Для изменения фоновой группы повторите view из desktop_views в desktop_status и desktop_set_mode. Перечитайте обе группы после обмена фокусом. В сохранённой раскладке documentTab и noteState возвращают liveOverride. Второе число scrollAnchor — доля в десятитысячных от высоты строки на экране. При blockScroll=true доля относится ко всей строке исходника с переносами и зарезервированной областью вложения. Для закрытых вкладок аналогичные данные находятся в position.editorAnchorByte, editorAnchorFraction и blockScroll.


### Win03/04/14 · История и ревизии

Для панели history в desktop_recovery списки версий, даты и предварительный просмотр очистки возвращают revision. Это сохранённая ревизия открытой заметки. После её смены повторно прочитайте панель перед выбором индекса или применением плана. В главном окне canPreviewExpiry и canApply учитывают конфликт, ввод IME и незавершённое автосохранение этой заметки.


При опросе результата компоновки и её отмены по resultToken ответ phase=applied может содержать warning. В этом случае операция с файлами завершена. Перед следующей записью проверить desktop_save_states для обеих сторон и разрешить конфликты редакторов. Повторно применять ту же операцию не требуется.


### Canvas · Вложения в ячейках

Для desktop_canvas previewFor поле documents.objects[].slot обозначает номер документа в блоке. Для объекта в таблице column указывает столбец. В excerpts поля tableBlock и column указывают строку предпросмотра и столбец. beforeSlot показывает, сколько документов строки предшествуют фрагменту. Нумерация с нуля. Для каждого фрагмента дополнительно доступен display с inPreview, startByte, endByte и hiddenByBlock. Эти смещения относятся к text после сворачивания, верхние startByte и endByte остаются в полном тексте. Для скрытого целиком фрагмента видимых смещений нет. В actionsFor объект display указывает tableBlock и column для ссылки в ячейке или внутри фрагмента этой ячейки. Внутри вложенной таблицы указана ближайшая ячейка. После сворачивания обновить previewToken и список действий.


### Canvas · Цепочки вложений

В desktop_canvas previewFor массив excerpts упорядочен по позиции в полном тексте, родитель предшествует вложениям. depth начинается с единицы. Для вложенных фрагментов parentStartByte указывает startByte родителя. Диапазон родителя включает текст дочерних фрагментов. Для поиска и actionsFor поля embeddedNote, embedDepth и embedStartByte указывают ближайший фрагмент, содержащий совпадение или действие. Повторные включения различаются позицией. Для навигации по свёрнутому тексту используйте display и актуальный previewToken.


### Canvas · Строки Bases

В desktop_canvas previewFor у готового образца в documents.samples доступны sampleId, rowPaths, covers, widths, groupLabel и groupStarts. Позиции rowPaths и covers соответствуют rows. В groupStarts для первой видимой строки группы указан массив из подписи и общего количества строк группы. Остальные элементы равны null. Для перехода к файлу выберите в actionsFor действие с baseRow по block, slot, sampleId и row. Индексы начинаются с нуля. В desktop_canvas_open передайте index и token этого действия, путь и ревизию холста, узел и разрешённый mode. Для открытия представления базы используйте исходную ссылку. После пересчёта образца обновите previewToken и действия.


### Canvas · Действия ячеек Bases

У образца в documents.samples поле cellStyles содержит записи по индексам row и column. У обычных текстовых ячеек записи нет. checked передаёт логическое значение или null. icons и html используют байтовые границы UTF-8 по сокращённому значению rows. images и links перечисляют элементы ячейки, moreImages и moreLinks показывают число оставшихся. Для открытия использовать действия из actionsFor с тем же sampleId. Поле baseRow.part принимает значения file, cover, image или link. У image и link имеются column и одноимённый индекс элемента. Все индексы с нуля. Доступность проверять по текущим действиям, поскольку веб-просмотр может быть выключен. Для перехода к представлению целиком использовать ссылку на базу.


### Черновики после запуска

| Действие | desktop_recovery_control | Где прочитать результат |
|---|---|---|
| Открыть или скрыть уведомление | openDraftNotice или dismissDraftNotice с token из desktop_state.draftNotice | desktop_state.draftNotice и при открытии desktop_recovery |
| Показать требующие проверки или все версии | reviewDrafts или allDrafts с token списка | desktop_recovery возвращает reviewOnly, reviewCount, allCount и diskAtScan у записей |
| Перейти к первому отличию | firstDifference с token предпросмотра | desktop_recovery возвращает page, pageStartByte и diskAtPreview |


### Markdown · Контекстные меню таблицы

| Действие | Запрос desktop_table с table | Результат |
|---|---|---|
| Правая кнопка на маркере строки данных | grip=row, gripIndex от 1 | gripMenu.first, last и items |
| Правая кнопка на маркере столбца | grip=column, gripIndex от 0 | В items отмечено общее выравнивание столбцов |
| Добавление снизу или справа | grip=appendRows или appendColumns | В items перечислены допустимые количества с учётом предела в 64 столбца |
| Выполнить пункт | Передать items[].control с token и прежним view в desktop_table_control | Повторно запросить desktop_table, проверить selection и строки данных. Для copy проверить state в ответе команды |


### Win18 · Регистрации текущего пользователя

«Настройки → Обновления → Сверить файлы» соответствует desktop_updates_control с inspectInstall. Дождаться desktop_updates.phase=installReport. Сверить installation.associations.uri, openWith, startMenu и scope с интерфейсом и отчётом ckobs install:check. Для переноса привязок служит отдельный локальный сценарий владельца.


### Дерево · вложения

| Действие | Запрос | Результат |
|---|---|---|
| Создать дубликат | desktop_tree_control с requestAttachmentCopy | desktop_recovery без view, panel=attachment, destination |
| Удалить в архив | desktop_tree_control с requestAttachmentTrash | desktop_recovery без view, revision, bytes и confirm |
| Подтвердить | desktop_recovery_control с confirmAttachmentCopy либо confirmAttachmentTrash, token и path | desktop_recovery с writeId, затем desktop_tree |
| Вернуть удалённый файл | desktop_archive и desktop_archive_control с restoreAttachment | desktop_recovery с writeId, затем desktop_tree |


### Дерево файлов · дублирование папки или нескольких файлов

В desktop_tree найти строку с requestTreeCopy. В desktop_tree_control передать operation=requestTreeCopy, актуальный token и path папки с завершающим слешем либо одного из выделенных файлов. Для отдельного окна указать view. Выделение относится к исходному окну.

Далее в главном окне без view запросить desktop_recovery. Для panel=treeCopy дождаться phase=confirm, прочитать path новой папки без конечного слеша, revision, files, bytes, sourceCount и items. Поле relative задаёт путь внутри копии, пустое значение обозначает корень. Страницы читать по nextOffset с token и offset. Для записи через desktop_recovery_control передать operation=confirmTreeCopy, точный path назначения и token этого просмотра. Для отмены использовать close. Результат читать через desktop_recovery только с writeId из lastWrite.id. При phase=error доступно закрытие без записи.


### Заголовок заметки и быстрый переход

В desktop_note_title массив menu перечисляет пункты контекстного меню в порядке интерфейса. Поля title, operation, available и clipboard обозначают подпись, действие, доступность по текущему состоянию редактора и запись в буфер. Поле unsaved показывает отличие текста редактора от сохранённой заметки. Для группы или отдельного окна указывайте тот же view при чтении и выполнении desktop_note_path_control. Во время ввода, при конфликте или изменении файла на диске действие может быть отклонено. При правке текста получите свежий token.

В desktop_quick_control выберите строку через select с path, затем заново прочитайте desktop_quick. В обоих инструментах чтения linkPreview содержит path и текст ссылок без записи в буфер. copyWiki означает вики-ссылку, copyMarkdown означает Markdown, copyLink использует текущую настройку. Значение null у формата означает, что безопасная однозначная ссылка недоступна. Выбирайте действие из actions для текущей строки. Копирование заменяет буфер обмена, настройка хранилища сохраняется. В быстром переходе для операции укажите точный path и актуальный token.


### Следы незавершённых файловых операций

В desktop_state поле draftNotice.stagingFolders отражает отдельный счётчик временных папок на момент открытия. Даже при attention=0 можно вызвать openDraftNotice с актуальным токеном уведомления. В desktop_recovery дождаться replacementFolders.pending=false. Поле kind принимает replace, trash либо copy. Для replace поле preparedFileName содержит .prepared. Для остальных оно равно null. Имена могут относиться к действующим операциям. contentsVerified=false означает, что приложение не проверяло содержимое. После replacementFolder и чтения нового токена revealReplacement открывает расположение в Проводнике. Автоматического удаления и восстановления нет.


### Восстановление на выбранном экране

В desktop_layouts поле displays содержит доступные экраны, их displayNumber, размер рабочей области в логических пикселях, current, primary и displayIdentity. Значение monitor означает привязку к интерфейсу монитора Windows, platform означает запасной идентификатор GPUI. В desktop_views это поле доступно в windowStates. Исходный системный путь интерфейса не передаётся.

Для сохранённой раскладки используйте name и windowPlacements=true. Для каждого отдельного окна displayTargets содержит прогноз размеров и смещения на доступных экранах. У displayMatch возможны monitor, platform, legacy для совпадения со старым идентификатором, unavailable либо null при автоматическом выборе. Числа displayNumber действуют для текущего списка дисплеев приложения.

В desktop_layout_control с operation=load передайте name, reviewed=true, свежий token и displayNumber. Не объединяйте displayNumber с onCurrentDisplay. При изменении состава или параметров экранов перечитайте desktop_layouts. Дождитесь окончания windowsPending, сопоставьте desktop_views с прогнозом. Основное окно остаётся на месте. Сохранённая раскладка не меняется. При CK_SECOND=1 основной монитор исключён из списка назначения.


### Верхняя строка заметки

desktop_status возвращает note.viewport для редактора и чтения. Для фоновой группы и отдельного окна передайте view выбранной заметки из desktop_views. Если геометрия ещё не готова, версия страницы устарела или активен ввод IME, возможно значение null. После смены режима перечитайте состояние после отрисовки.

Поле scrollY указывает смещение от начала в логических пикселях. byte отсчитывается с нуля в текущем буфере UTF-8. line, column и columnUtf16 отсчитываются с единицы. В unit=text fraction выражает долю скрытой части перенесённой строки в десятитысячных. В unit=block она относится к исходному блоку с учётом места под вложения. Для чтения вложенной заметки байт указывает на встраивание в родительской заметке. Для переходов между режимами сравнивайте позицию в исходнике, высота представлений может отличаться.


### Vim в основном и отдельном окне

Включить vimMode, выбрать редактируемую заметку и получить token через desktop_editor. В desktop_vim передать тот же view, token и одну команду в command. Для перехода к парной скобке используйте %, для перехода к середине исходника 50%. Чтобы выделить содержимое скобок, выполните v, перечитайте desktop_editor и выполните i[ с новым token. Для замены названия в вики-ссылке используйте ci[. Если получен confirm, проверьте before, after и offset, затем повторите исходный запрос с confirm. После входа в INSERT используется desktop_edit. Команда Esc возвращает обычный режим. См. [клавиши Vim](VIM.md).


### Восстановление в другую папку

В главной панели trash после inspect прочитайте desktop_recovery. Для сохранения в другом месте передайте desktop_recovery_control с operation=setDestination, исходным path и destination вида Архив/План.md. Снова прочитайте desktop_recovery. Используйте свежий token и те же path и destination. Для сохранения исходной записи выберите copyAs при canCopyAs. Для восстановления с удалением записи после сверки файла выберите restoreAs при canRestoreAs и передайте removeFromTrash=true. Поле restoreAsCopy относится только к автоматическому выбору имени при обычном restore. У явно заданного пути нет автоматической замены имени.

Опросите desktop_recovery с writeId из lastWrite.id, даже если панель закрылась. При saved и trashRecordRemoved=false файл уже создан, очистка не подтверждена. Повторять запись не нужно.


### Восстановление файлов в настройках

Действию «Сохранить копию как…» на странице сохранённых версий соответствует desktop_archive_control с operation=restoreCopyAs. Выберите preview через desktop_archive, просмотрите содержимое или размер и хеш вложения. Передайте token, path, index, reviewed=true и точный destination в существующей папке с тем же расширением. Для проверки используйте desktop_recovery с writeId и сопоставьте lastWrite.path с destination. Операция сохраняет исходную запись для заметок и вложений. Для удаления записи корзины заметок после восстановления используется отдельное действие restoreAs в панели trash.


### Обновление индекса

В версии 1.0.1 в desktop_state поле indexEvents относится к открытому хранилищу на Windows, Linux и macOS. При отсутствии наблюдателя значение null. Поле mode показывает starting при запуске, subscribed при активной подписке и polling при работе только с периодическим обходом. Счётчик batches показывает число обработанных групп уведомлений об изменении уже известных заметок и холстов. Счётчик resets показывает запросы полного сброса при потере событий, переполнении или структурных изменениях известных папок. Имена файлов, тексты и абсолютный путь в эти поля не входят.

Изменение счётчика означает, что клиент принял уведомление к обработке. Для подтверждения результата сверяйте саму выдачу поиска и данные графа после завершения фонового обновления. При открытии другого хранилища начинается новый отсчёт.


Win03/11/12 · В загруженном desktop_canvas поле checkingSources показывает фоновую сверку JSON и зависимостей, cardsQueued означает запрос на следующее обновление карточек, baseRowsPending отмечает сверку или очередь таблиц внутри холста. Дождаться снятия этих признаков, проверить externalChange и повторно прочитать карточки и таблицы. Ревизия JSON может остаться прежней при изменении Markdown. Для отдельной и встроенной Bases учитывать rowsPending и checking. Счётчик desktop_state.indexEvents.batches означает получение событий, а не окончание обработки.


В desktop_canvas использовать cardsPending для ожидания принудительного обновления от постановки в очередь до приёма нового результата. В этот период запросы текста карточки, кода, фигур, задач, действий и страниц поиска могут вернуть ошибку обновления. Перечитать состояние и получить новые токены с нулевого смещения. Обычная сверка без принудительной загрузки сама по себе не блокирует запросы.


Win03/04 · desktop_state.draftNotice.interrupted показывает, сколько из записей attention обнаружены под временным именем. В списках версий desktop_recovery и desktop_archive, истории редактора, истории отдельного окна и JSON команды ckobs history поле interrupted указывает на такую запись. Вид версии остаётся draft. Для восстановления перечитать предпросмотр по актуальному токену и сохранить копию. Одинаковое содержимое двух записей возможно при прерывании обновления. Удалять их автоматически нельзя.


### Win07/08/14 · Частичные назначения и вставка в Markdown

В desktop_preview_shortcuts поле acceptedKeys содержит распознанные уникальные сочетания до проверки владельцев. При partial=true есть и отклонённые элементы с индексами в problems. По умолчанию такая строка не выбрана. Включите её sourceId в only вместе с остальными нужными строками и получите новый token. Проверяйте status, conflicts и after. Даже в replace к прежним сочетаниям можно только добавить допустимые. Если все элементы отклонены, назначение не снимается. Пустой исходный массив по-прежнему может снять назначение в replace. Списки длиннее 16 элементов пропускаются целиком. В настройках для partial нужен selectReviewRow. Выбор всех сохраняет ручные отметки таких строк, снятие всех сбрасывает их. Для aliasConflict через selectReviewRow снимите лишние варианты.

| Действие | ID для desktop_execute | Чтение результата |
|---|---|---|
| Вставить вики-ссылку | insert-wikilink | desktop_editor |
| Встроить заметку или файл | insert-embed | desktop_editor |
| Вставить тег | insert-tag | desktop_editor |
| Переключить орфографию | toggle-spellcheck | desktop_settings, spellcheck |
| Сменить режим открытия | toggle-default-view | desktop_settings, defaultView |

При работе с выделениями используйте desktop_editor_command с ID из меню и актуальным токеном нужного вида. Для неактивной группы проверьте activationMenu. Команды вставки изменяют текст одним действием. Встроенный адрес вводится между скобками, имя тега после решётки. При выделении допустимого текста его направление сохраняется.


### Win09/14 · Прикрепить файлы

Получить desktop_editor для нужного окна. Для команды attach-file передать в desktop_editor_command актуальные view, token и id. Необязательный массив attachments принимает от 1 до 32 точных путей поддерживаемых медиа из индекса открытого хранилища. Без массива откроется системный выбор файлов. Команда desktop_execute с id attach-file также открывает диалог. Произвольные внешние пути через MCP не принимаются.

Сверить sequence и дождаться выхода desktop_editor.picturePaste.state из pending. Возможны inserted, cancelled и failed. При успехе paths содержит пути в порядке вставки, path — первый путь. Проверить warning, error и фактический текст редактора. Предупреждение о черновике не означает, что требуется повторная вставка. При отмене после изменения выделения запросить свежий token. Ctrl+Z в редакторе отменяет вставку ссылок, файлы остаются.


### Win06/08/12/14 · Незавершённая правка встроенной базы

Перед desktop_set_mode прочитайте desktop_status с view из desktop_views. Если note.embeddedBasePending=true, есть правка во встроенной базе текущей заметки или связанного редактора, для которого меняется режим. У обычных соседних групп свой режим. При блокировке modeToken равен null. Для поиска владельца откройте desktop_layouts с pending=true, строки embeddedBase. Завершите или отмените форму и заново получите состояние. После переноса убедитесь, что сменились только ожидаемые вкладки.


### Win10/14 · Поиск с контекстом

В панели поиска и в поле фильтра графа доступны операторы precededBy, notPrecededBy, followedBy и notFollowedBy. Для desktop_search_control передайте insertOperator с operator и свежим token. Выделение используется как буквальный текст совпадения. Оператор экранирует специальные символы и выделяет заполнитель prefix или suffix. Без выделения сначала замените word. В графе используйте вставку оператора в выбранный фильтр, чтобы передать запрос с нужной группировкой. После вставки перечитайте поле, выделение и токен.

Запрос /(?<=проект )план(?= на неделю)/ находит «план» внутри «проект план на неделю». Для file:/отчёт(?!-черновик)/ совпадением служит «отчёт» без следующего за ним суффикса «-черновик». Проверки контекста не входят в подсвеченный диапазон. Синтаксис и ограничения описаны в KNOWN-ISSUES.md.


Win03 · После удаления или отказа чтения сверить desktop_save_states с verifyOwner, token и verifyDisk=true → verification.disk.confirmedMissing. В открытом сравнении проверить desktop_conflicts → diskStateAtOpen, diskCurrent, localCurrent, canKeepBoth и copyInRoot. При unavailable восстановить доступ, обновить сравнение через desktop_conflict_control refresh и получить новый token.


Win12 · Значок ! во вкладке или в поиске представлений → desktop_base или desktop_base_embeds с section=views и issuesOnly=true → items[].viewIssue. Кнопка «Открыть представление» предлагает первый вид без ошибки структуры в полном списке. Передайте его viewIndex в desktop_base_navigate или desktop_base_embed_control с operation=view. После загрузки сверьте viewIndex и error.


Win11 · В диалоге правки Canvas дополнительные поля JSON листаются кнопками или Shift+PgUp/PgDn. Через MCP запросите desktop_canvas с draftField=extraFields и draft.token. Для перехода передайте desktop_canvas_draft с operation=fieldPage и index. Сверьте draft.extraFields.page и новый token. Перелистывание не записывает холст.


Win16 · Настройки синхронизации → примеры путей до и после переноса → desktop_pair_exclusions с before, after и при необходимости previewFolders и previewFiles. Сверить localStatus у каждого пути и сохранённые folders и files. После desktop_set_pair_exclusions перечитать без параметров preview.


Win17 · Вырезка из Web Clipper → desktop_clip → completedTaskCount и taskCount. Для сверки состояния пунктов и нумерации использовать текст предпросмотра. Поле состояния пункта меняется в браузерном расширении до копирования.


Win15 · Команда «Панель вкладок» из examples/extensions/dashboard.json → desktop_execute по ID из desktop_commands → desktop_extensions с operation=view. Сверить activeView, workspace.layout и activity. Для отделения, возврата, очистки и закрытия использовать desktop_extension_control с актуальным token и reviewed=true.


Win16 · В сетевом режиме pair показывает comparison, restoreDirection и canRestore в inventory. Для конфликта удаления при изменении выбрать восстановление вручную, сверить operation=restore, comparison и restoreDirection на экране confirmation через pair. После подтверждения в приложении перечитать inventory и проверить equal, pending=false.


Win08/14 · Выделить видимый текст форматированного диапазона можно через desktop_reading_selection_control с operation=selectMarkdown, anchor и head в байтах UTF-8 корневой заметки. После этого сверить endpoints, selectedRuns и selectedText через desktop_reading_selection. Для проверки полного перехода режимов сначала выделить Markdown в редакторе и выполнить desktop_set_mode. После возврата сравнить исходный диапазон и направление.


### Win10 / Win14 · Меню найденного файла и совпадения

| Действие | Чтение меню | Вызов и чтение результата |
|---|---|---|
| Контекстное меню строки поиска | desktop_search с section=resultMenu, прежним view, token, path и необязательным абсолютным hit | desktop_search_control с тем же адресом и operation, при копировании добавить part. Проверить desktop_views или lastMatchCopy в desktop_search для проверяемого совпадения. |
| Меню результата запроса в чтении или Live Preview | desktop_query_blocks с section=resultMenu, прежним view, token, row, group, path и необязательным hit на текущей странице | desktop_query_control с тем же адресом и operation, при наличии part либо separate. Проверить desktop_views или lastMatchCopy строки desktop_query_blocks. |

В items разделители помечены separator, вложенные items содержат подменю. Чтение списка не меняет буфер. Для строки файла пропускайте hit целиком. При verifySource цель дополнительно проверяется во время действия. Наличие команды не гарантирует, что в Markdown есть подходящий заголовок или уникальный ^id.


Для обратных ссылок и несвязанных упоминаний запросить desktop_backlinks с part=menu, прежними surface, section, view, panelPath, token, source и при необходимости абсолютным hit без параметров страниц. В desktop_backlink_control передать те же селекторы, path и revision цели, operation пункта и только при наличии его part. Для файла без hit используется open, для совпадения go. Проверить переход в desktop_views и перечитать desktop_backlinks.


### Win06 / Win14 · Создание хранилища

| Действие | Команда | Наблюдение |
|---|---|---|
| Открыть форму | desktop_new_vault_control open | desktop_state dialogs creatingVault и desktop_new_vault open |
| Имя, учебные файлы и фокус | desktop_new_vault_control name, examples, focus с актуальным token | desktop_new_vault name, examples, language, composing |
| Выбрать папку и создать | Локальные действия в основном окне | parentSelected, validDestination, creating, hasError. Смена хранилища завершает доступ к окну из прежнего сеанса. |
| Закрыть форму | desktop_new_vault_control cancel с актуальным token | desktop_new_vault open=false |


Win14 / Win18 · После «Сверить файлы» в настройках обновлений прочитать desktop_updates, installation.localBuild. Для локального комплекта сверить sourceSha256, version, mcpVersion и target с данными упаковки. В таком комплекте installation.candidate пуст. Для версии из коммита сверяется installation.candidate.commit. Поле declaredSigner описывает заявление в комплекте. Отдельно проверяйте подпись издателя.


### Выбор сочетаний внутри команды

В desktop_preview_shortcuts и desktop_import_shortcuts передайте omit как массив объектов с sourceId и chord из acceptedKeys. Для selectable=true можно исключить часть сочетаний, сохранив хотя бы одно. Повторы и отсутствующие ключи отклоняются. omittedKeys перечисляет исключения. additive=true сохраняет прежние назначения при добавлении. Сверьте after и conflicts у всех затронутых строк. Повторите omit без изменений при перелистывании и применении.

В открытых настройках используйте selectReviewKey с kind=hotkeys, row, chord и selected. Выбор сочетания внутри строки не меняет отметку самой команды. Получите свежий token перед следующим действием.


### Разделители, группы и поиск в чтении

В desktop_groups у видимых разделителей есть dividers[].menu. В развёрнутом режиме groupMenu перечисляет группы, selected отмечает текущую. Для available=true передавайте в desktop_group_control token, operation и только присутствующее в пункте поле group или divider. Для balance оба поля пропускаются. Подписи могут содержать данные из заметок.

В режиме чтения desktop_find при pending=false возвращает counterMenu в порядке интерфейса. Передавайте в desktop_find_control path, token, прежний view и operation. Для goTo добавьте matchNumber с нумерацией от единицы. После перехода перечитайте выдачу.

| Действие в 1.0.1 | Инструмент | Чтение результата |
|---|---|---|
| Открыть PDF и сверить движок просмотра | pdf_navigate для открытого документа | pdf.renderer по умолчанию hayro. После loading=false проверить error, pages, viewport и annotationState |
| Изменить и очистить фильтр исходящих ссылок в отдельном окне | reference_control с operation=filter | references, затем suggestions с новым token после очистки. Вызов suggestion_control со старым token должен быть отклонён |
| Вынести выбранный PDF, открытый в нескольких группах | views → pdf.canDetach, затем window_move с operation=detach и view исходной группы | Обновить views и выбрать pdf.addressable=true. Для pdf, pdf_navigate и pdf_text передать path и pdfView. Проверить страницы в обоих окнах и после возврата |
| Вынести выбранную вкладку .base и проверить выбранное представление | views → base.canDetach, затем window_move с operation=detach и view исходной группы | Обновить views, выбрать base.addressable=true, сопоставить base.viewIndex и base.viewName. Для base, base_navigate и операций над планом передавать path и baseView. Для возврата использовать window_move с operation=dock и view отдельного окна |

| Действие в 1.0.1 | Инструмент | Чтение результата |
|---|---|---|
| Пересчитать включённые фрагменты под текущую ОС | css_colors, затем preview_css_colors и apply_css_colors с operation=snippets, snippetAction=recalculate, snippetRevision и токеном применения | css_colors.import.platformClass, snippets.revision и обе палитры. Сопоставить statusBarStyle.after с полем style в status главного и отдельного редактора |
| Наблюдать изменение оформления в декларативной панели | extensions с operation=view при открытой панели с блоком appearance | widgets → appearance, журнал appearanceChanged и счётчик при наличии подписки. Сравнить в главном и вынесенном окне |

В 1.0.1 desktop_pair предлагает git на пяти платформах. gitInstalled сообщает только о наличии файла Git в поддерживаемом расположении. Доступ к ветке требует ручного запуска из интерфейса. desktop_publish возвращает edition.separatePreview по фактическому режиму. Вызов focusPreview доступен только для запасного окна. Для печати дождитесь edition.printable.

1.0.1 · desktop_tree_control с operation=navigate, direction=nextMatch и prefix выбирает следующий видимый файл или папку с таким началом имени. Сравнение нечувствительно к регистру и форме Unicode. После последней строки поиск продолжается с первой. Если совпадений нет, позиция сохраняется. Для сохранения выделения используйте mode=moveCursor.

В desktop_reference_control для panel=outgoing и operation=filter доступны query со значениями is:embed, is:link, is:fragment, is:repeated, is:block (фрагмент с идентификатором блока), is:self (адрес начинается с #), is:web (HTTP и HTTPS), is:uri (Obsidian и CheKakObs). В начале запроса можно совместить несколько условий через пробел и исключать их знаком минус. Затем можно указать одну фразу с префиксом target:, label: или text: либо без него. Например, is:repeated -is:embed label:Мой план. Фильтруются группы. В desktop_references поле embedCount показывает число встраиваний, uses[].embedded — тип конкретного вхождения. После изменения фильтра запросите новый token. Для ссылки вокруг изображения fullMatch у внешней ссылки включает подпись целиком, у внутреннего изображения включает восклицательный знак.

1.0.1 · desktop_video возвращает outputFrame при наличии кадра. width и height обозначают его размеры. Для FFmpeg fps — расчётная частота показа с учётом скорости, adaptive показывает доступность данных о размере из ffprobe. Для WebView2 эти два поля равны null. Реальную частоту вывода нужно измерять отдельно.

В 1.0.1 desktop_editor возвращает vimDetails для основного редактора вкладки с включённым Vim. Показаны режим, незавершённая команда, ожидание символа, наличие записанной правки, тип регистра, источник поиска и позиция для вертикального движения. preferredColumn отсчитывается с нуля. Содержимое регистра и текст записи в ответ не включаются.

В desktop_vim команда f, F, t, T или r принимает одну графему до 128 байт UTF-8. Примеры допустимых отдельных команд — 2fя, dt, и r🦀. Также доступны поиск слова, повтор поиска, абзацы, смена регистра и повтор правки точкой. Для изменяющих команд по-прежнему нужно проверить before, after и offset и повторить запрос с confirm. После смены запроса поиска, его области, режима, регистра или записанной правки получите новый token. Перечень в [справке Vim](VIM.md).

1.0.1 · desktop_videos сообщает backend. Для macOS предусмотрено значение avfoundation, при определении декодера возможно detecting. Для отложенной загрузки возвращается suspended. Выбранный декодер может измениться до получения первого кадра. Формат outputFrame и управление скоростью общие для AVFoundation и FFmpeg.

1.0.1 · desktop_vim принимает одну команду Ex, например :12, :2,5d, :%sort u или :%s/old/new/g. Правки требуют предпросмотра и confirm с тем же token. Сохранение и закрытие через Ex недоступны. Для истории используйте desktop_undo и desktop_redo. Не проверено.

### Возврат документа в другую группу

Для отдельного окна Canvas, Bases или PDF прочитать desktop_views. Поле dockGroups.origin содержит номер исходной группы, dockGroups.available перечисляет группы главного окна, принимающие вкладку без объединения с другим видом. Нумерация с единицы. В desktop_window_move передать текущий view, operation=dock и group. Без group документ возвращается в исходную группу. Для положения относительно вкладки использовать before или after с anchor вместо group. После переноса обновить desktop_views. При изменении состава групп или незавершённом редактировании операция может быть отклонена. Не проверено.

### Несколько отдельных окон одного файла

Если открыто два или больше отдельных окон с одним путём, сначала запросить desktop_views. Выбрать view нужного окна по windowNumber и dockGroups.origin. В команды документа передавать path вместе с canvasView, baseView или pdfView. Для изображения в отдельной Bases передавать путь изображения в path, путь базы в basePath и идентификатор базы в baseView. Запрос без идентификатора при нескольких отдельных окнах отклоняется. После переноса или закрытия заново прочитать desktop_views.

### Непрерывная прокрутка PDF

В desktop_pdf_navigate операции continuous и singlePage явно выбирают режим. При нескольких окнах передавайте актуальный pdfView. В desktop_pdf поле continuous показывает выбранный режим. viewport.visiblePages перечисляет отрисованные страницы в области просмотра. Для каждой возвращаются page, origin и size в логических пикселях и visiblePageRect в долях страницы. Верхняя страница остаётся активной до перехода границы. Для работы с выделением на другой странице сначала выберите её через operation=page. Команды lineUp, lineDown, screenUp и screenDown принимают текущие page и token из viewport и переходят через границу. После перемещения или загрузки нового листа обновите состояние.

1.0.1 · PDF. При открытой панели аннотаций дождаться annotationState.ready. У аннотации Link поле targetPage содержит номер страницы внутри PDF с единицы либо null. Для desktop_pdf_navigate с operation=followLink передать текущую page, index с нуля и token из annotationState. После перехода получить состояние заново. Внешние действия недоступны. Приёмка впереди.

1.0.1 · Параметры перехода PDF. У элементов оглавления и аннотаций targetView описывает размещение целевой страницы. Xyz содержит левую координату, верхнюю координату и коэффициент масштаба. FitH и FitV задают одну координату, FitR содержит прямоугольник в порядке слева, снизу, справа, сверху. Числа передаются в тысячных долях единицы PDF, для масштаба 1000 означает 1×. Пустое значение параметра сохраняет соответствующую позицию или масштаб. Fit показывает лист целиком. При отсутствии targetView доступен только переход на указанную страницу. После followLink и openSidebarItem дождаться загрузки целевого листа перед чтением его положения.

1.0.1 · PDF. Поле viewport.contentBounds содержит левую, верхнюю, правую и нижнюю границы небелого содержимого в долях повёрнутого листа. Для пустого листа или недоступной геометрии возвращается null. FitB вписывает этот прямоугольник целиком. FitBH и FitBV вписывают его по одной оси с учётом поворота.

1.0.1 · Переход в нижнюю группу

- В палитре доступна команда follow-link-below. Сочетание можно назначить самостоятельно.
- Для исходящих ссылок desktop_reference_control принимает followBelow с точным target, индексом и актуальным токеном. Для followValue в панели свойств и для перехода из desktop_property_list_control используется paneType=down.
- Для desktop_follow_link, desktop_card_control и desktop_follow_property доступно destination=below.
- В desktop_hover_control передаётся below=true при canSplit. Выбирается только одно направление из split, below и window.
- После выбора из списка одноимённых файлов направление сохраняется. Обновить состояние групп и активного документа после перехода. Проверка на релизном кандидате впереди.

1.0.1 · Переходы из графа и Canvas

Для desktop_graph с part=links поле sourceEditors перечисляет размещения исходной строки Markdown или карточки Canvas. Поле choiceEditors показывает общие варианты для одноимённых целей. В desktop_graph_control передать index, актуальный token и editor для openSource или openChoices. Значения tab, right, down и new соответствуют вкладке, правой группе, нижней группе и отдельному окну. Без editor сохраняется обычное открытие. После openChoices нужен явный выбор в desktop_picker. После перехода сверить активный документ и выделенный фрагмент.

Для desktop_canvas_open использовать mode=below, если он присутствует в modes требуемой строки actionsFor. Проверка актуальности карточки и представления Bases сохраняется. Отдельное окно Canvas передаёт запрос главному окну.

1.0.1 · При активном графе учитываются веб-страницы и видео в видимых соседних группах. При разворачивании группы скрытые вкладки исключаются из списка отображаемых страниц. Проверка на финальном этапе.

1.0.1 · Кнопки выделения строк и столбцов в панели диапазона Bases соответствуют rangeAction=rows и rangeAction=columns. Сравнить возвращаемые границы и курсор со сценариями клавиатуры и мыши при финальной приёмке.

1.0.1 · В section=suggestions для Bases и встроенных баз появляется kind=dateFormat после открывающей кавычки строки .format(). Поля start, end, cursor заданы в байтах UTF-8. Подставляется строка с кавычками. Вычисление формулы и чтение связанного файла для подсказки не требуются.

1.0.1 · В предпросмотре шаблона главный и дополнительный редакторы передают reviewedAt с местной датой, смещением и часовым поясом. При смене даты или зоны требуется выбрать шаблон заново. Приёмка не проводилась.

1.0.1 · В дереве файлов при фокусе на строке Ctrl+Enter соответствует openDuplicate для Markdown, Ctrl+Alt+Enter соответствует openRight, Ctrl+Alt+Shift+Enter соответствует openDown, Ctrl+Shift+Enter соответствует window. На macOS вместо Ctrl можно использовать Cmd. Возможности строки определяются canOpenDuplicate, canSplit и canOpenWindow. Ctrl+пробел переключает выбор строки, Ctrl+Shift+пробел расширяет выделение в режиме addRange. Ctrl+A выбирает файлы, Ctrl+C копирует пути, Ctrl+Shift+C копирует ссылки. Приёмка ожидается.

1.0.1 · В desktop_references для panel=outgoing раскройте details, получите свежий token, выберите видимые index и occurrence. В part=menu эти строки предлагают sourceRight и sourceDown для групп в основном окне и sourceWindow для отдельного окна. Передайте в desktop_reference_control тот же path, panel, view при наличии, token, index, occurrence и выбранную operation. Поле target не требуется и отклоняется. Открывается фрагмент заметки, содержащий ссылку. Для перехода по самой ссылке используйте follow, followSplit, followBelow или followWindow с точным target. Приёмка ожидается.

1.0.1 · В desktop_references поле sourceOperations перечисляет действия открытия исходного фрагмента. Поле sourceOccurrence определяет применимость occurrence. В desktop_reference_control с panel=footnotes операции sourceRight, sourceDown и sourceWindow принимают index для текста сноски и необязательный occurrence для видимого маркера. С panel=properties передайте только index поля без occurrence для перехода к строке YAML. В outgoing указание occurrence обязательно. Для каждого действия повторите свежие token, path и view при работе с отдельным окном. Фактическое открытие проверьте через desktop_views. Приёмка ожидается.

1.0.1 · Быстрый переход. В desktop_quick у строки с действием tab поле tabBehavior принимает new для заметок и медиа, openOrFocus для PDF, Canvas и Bases. Во втором случае desktop_quick_control с operation=tab открывает или выбирает вкладку в главном окне. Для вынесенного PDF, Canvas или Bases действие tab выбирает оставшееся представление в главном окне. Если все представления вынесены, используйте right или down для дополнительной группы. Для перехода в отдельное окно используйте window. После изменения расположения получите новый token. Проверка ожидается.

1.0.1 · Переход к документу во вкладке. Для дерева используйте openDuplicate при canOpenDuplicate. В поиске и обратных ссылках используйте duplicate при canOpenTab. Во встроенном запросе доступно open с separate=true при canOpenTab. Для закладки используйте paneType=tab из additionalPaneTypes. Поле tabBehavior указывает new для новой вкладки заметки или медиа и openOrFocus для открытия или выбора PDF, Canvas и Bases в главном окне. При переносе файла в отдельное окно или отключении его модуля обновите список и token. Ожидает приёмки.

1.0.1 · Отдельные окна документов. Действия right и down в быстром переходе, дереве, закладках, запросах и поиске могут открыть ещё один вид PDF, Canvas или Bases в главном окне. Уже вынесенное окно сохраняется. Когда существует вкладка в главном окне, tabBehavior=openOrFocus направляет к ней. Состояние групп и вынесенных окон участвует в расчёте token. После изменения раскладки повторно получите действия и идентификаторы представлений. Ожидает приёмки.

1.0.1 · Переходы по ссылкам. desktop_uri для открытия с paneType=tab сообщает tabBehavior и effectivePaneType. Для PDF, Canvas и Bases вкладка выбирается в главном окне, даже если отдельно открыто другое представление. При отсутствии свободной вкладки у полностью вынесенного файла используйте split или down. Исключение для неявного открытия через file:/// сохраняет возможность показать отдельное окно. paneType=down открывает нижнюю группу через CheKakObs. Поддержаны фрагменты PDF, Bases, Markdown и медиадиапазоны. В графе используйте tab из списка разрешённых действий узла или источника, на холсте выбирайте beside из modes. Ожидает приёмки.

В 1.0.1 desktop_hover сообщает canOpenTab для заголовка, целей и Canvas. В desktop_hover_control операции open, follow, openCard и openEdge принимают ровно одно направление при явном выборе (tab, split, below или window). Для веб-ссылки Bases в follow требуется точный reviewedUrl. Приёмка ожидается.

В 1.0.1 player передаётся строкой без ведущих нулей вместе с точным path. В desktop_videos поле state содержит последнее доступное состояние проигрывателя либо null. Для скрытых окон данные могут устареть. Для актуального состояния открытого проигрывателя использовать desktop_video. Поле failed учитывает ошибки декодирования. Приёмка ожидается.

В desktop_suggestion_control операции sourceRight, sourceDown и sourceWindow открывают вхождение в исходной заметке справа, снизу или в отдельном окне. Передать path, revision, token, index на видимой странице, точный target и при работе в вынесенной панели тот же view. Операция open по-прежнему открывает целевую заметку. Приёмка ожидается.

Для строк desktop_suggestions с canOpenTarget команда desktop_suggestion_control принимает open, openTab, openRight, openDown и openWindow. Из отдельного окна openTab добавляет вкладку в нём, openRight и openDown открывают группу главного окна. previewSource и previewTarget соответствуют canPreviewSource и canPreviewTarget. После ответа pending запросить desktop_hover с тем же view без прежнего token карточки. Все операции строки требуют её index, точного target и актуальных path, revision, token. Приёмка ожидается.

В 1.0.1 desktop_web_control принимает openFind без query, если это действие есть в desktop_web.actions. Открывается поле поиска в режиме чтения с использованием уже загруженной страницы. Получить desktop_web заново с тем же view, дождаться readerPending=false и наличия find. Если поле не появилось, проверить message. С новым token отправить find с query и при необходимости caseSensitive и wholeWord. Приёмка ожидается.

В 1.0.1 desktop_web с links=true доступен для режима чтения WebView2. sameDocument показывает, остаётся ли переход внутри документа. anchorByte содержит смещение цели в байтах UTF-8 при наличии распознанного якоря. Проверять blocked и linksTruncated. При чтении только выделения ссылки не извлекаются. После follow дождаться loaded=true и readerPending=false, получить новый token. Нативная приёмка ожидается.

1.0.1 · В desktop_pdf параметр page для part=annotations и part=links выбирает активный или видимый соседний лист из viewport.visiblePages. При закрытой панели part=links возвращает только внутренние переходы. Для desktop_pdf_navigate followLink передайте page, annotationState.token и index выбранного элемента. Поле index относится к полному списку аннотаций, nextOffset к отфильтрованной выдаче. Для selectMark откройте аннотации и запросите part=annotations заново. Прокрутка списка и revealMark доступны для активной страницы. Приёмка ожидается.

1.0.1 · desktop_execute принимает точные псевдонимы из importIds у встроенных команд desktop_commands в главном и отдельном окне. expectedAction сверяется с текущим действием по основному ID. Для нажатия кнопок по ribbonToken и tabMenuToken нужен точный ID из соответствующего меню. Приёмка ожидается.

1.0.1 · Для импорта закреплений запросите token через desktop_palette. Передайте его в desktop_palette_control с operation=previewImport и source с содержимым command-palette.json. Проверьте add, unknown, duplicates, alreadyPinned и canApply. Для записи используйте operation=applyImport с теми же token и source, значением previewToken из просмотра и reviewed=true. Передача kind или id при импорте запрещена. После изменения палитры повторите просмотр. Встроенные строки desktop_palette возвращают importIds. Приёмка ожидается.

1.0.1 · Для переноса showUnsupportedFiles из предоставленного app.json используйте desktop_preview_editor_settings. Поле fileVisibility при изменении настройки показывает выбор selected, значение showOtherFiles и ожидаемое отображение в дереве explorerIfApplied и быстром переходе quickSwitcherIfApplied. Для включения явно добавьте showUnsupportedFiles в only и повторите предпросмотр. Для desktop_import_editor_settings сохраните те же source, only, token и передайте reviewed=true. При изменении доступности этих панелей до применения повторите просмотр. Файлы дополнительных типов открываются через показ расположения в файловом менеджере.

1.0.1 · desktop_settings возвращает alwaysUpdateLinks для открытого хранилища при доступной настройке. В desktop_set_setting передайте key=alwaysUpdateLinks, точное expected и value в виде строк true или false. Изменение влияет на будущие переносы из интерфейса. Предупреждения в плане сохраняют ручной просмотр. Настройка хранится отдельно от editor_settings. Во время переноса и восстановления изменение блокируется.

В 1.0.1 поле vimDetails.marks в desktop_editor содержит локальные метки вкладки. name — латинская буква a–z или апостроф для возврата, offset — позиция от начала документа в символах Unicode с нуля. Метки внутри скрытой части документа недоступны. После установки или удаления метки обновите токен редактора. Команда desktop_vim принимает ma, 'a, `a, '', :mark a, :ka, :delmarks a-c, :delmarks! и диапазоны Ex, например :'a,'by. Изменение текста по метке требует обычного подтверждения.

В 1.0.1 поле audioBackend в desktop_videos и снимке состояния видеопроигрывателя указывает выбранный обработчик звука (avfoundation, ffmpeg или webview2). Значение null возможно до получения кадра, при отсутствии звука или подходящего декодера. На macOS backend и audioBackend могут различаться. Наличие обработчика не гарантирует, что в файле есть звуковая дорожка или открыт аудиовыход.

1.0.1 · desktop_pdf_text принимает selection-uri, region-uri и annotation-uri. Они возвращают прямой URI CheKakObs для выделенного текста, области или аннотации. Для аннотации без собственного адреса используется прямоугольник. В desktop_pdf поле linkedRectangle хранит границы области из ссылки в координатах PDF. Во время ручного выбора команды region-link, region-embed и region-uri требуют законченного выделения. Вне этого режима можно скопировать открытую область со страницы. Для записи в буфер через desktop_pdf_navigate нужны copyClipboard, тот же format, page, token и overwriteClipboard=true.

1.0.1 · Импорт вкладок рабочего пространства. Откройте менеджер через desktop_layout_control show. Передайте только предоставленный пользователем текст копии workspace.json в поле json операции previewImport. Через desktop_layouts с imported=true прочитайте snapshot и form.import, для просмотра порядка используйте documentTabs=true. Операция set задаёт новое имя через value. После каждого изменения обновляйте token. Для apply укажите name=workspace.json, reviewed=true и snapshot из предпросмотра импортируемой раскладки. Операция cancel отменяет предпросмотр. Импорт не заменяет именованные раскладки и не переключает активную.

При импорте workspace.json счётчик form.import.windows показывает число отдельных окон после преобразования групп. Для просмотра размещения передайте imported=true и windowPlacements=true в desktop_layouts. Повторные окна PDF, Canvas и Bases сохраняют отдельные представления. В form.import.dockingGroups указано число дополнительных групп для возврата документов, когда все исходные группы уже содержат тот же файл.

1.0.1 · Для набора передайте текст предоставленной копии workspaces.json в previewImport. В desktop_layouts проверьте form.import.entries с полями source, name и skipped. Для каждой раскладки укажите imported=true и её итоговое name. При постраничном просмотре используйте snapshot выбранной раскладки. Для сохранения всего набора вызовите apply с name=workspaces.json, reviewed=true, свежим token и snapshot из form.import.batchSnapshot. Изменение имени через set доступно для одиночного workspace.json. Операция cancel отменяет весь набор.

1.0.1 · При previewImport поле source указывает workspace.json либо workspaces.json. Смотрите суммарные form.import.skippedPanels и skippedButtons отдельно от skipped для вкладок документов. Для выбранной импортируемой раскладки с imported=true проверьте sidebars, ribbon, display и inspectors=true. Предпросмотр не переносит тексты поисковых запросов, фильтры и данные сторонних панелей. Порядок и видимость кнопок применяются только к сохранённой раскладке.

1.0.1 · В desktop_videos и состоянии проигрывателя hasAudioTrack описывает наличие звуковой дорожки в исходном видео. true означает обнаруженную дорожку, false — подтверждённое отсутствие, null — недостаточно данных. Это поле независимо от muted, громкости, устройства и доступности декодера. В WebView2 результат зависит от доступности списка audioTracks после загрузки метаданных. При отсутствии списка значение остаётся null.

1.0.1 · При переходе с WebView2 на FFmpeg desktop_videos и состояние видеопроигрывателя показывают webViewError со значением 3 или 4. Это исходная ошибка, а поле error отражает состояние текущего проигрывателя. После переключения используйте тот же player и path. Дождитесь кадра перед play.

1.0.1 · desktop_vim принимает gj, gk, g0, g^ и g$ для экранных строк и j, k, 5| для исходных строк. В desktop_editor.vimDetails поле preferredColumn задаёт целевую ячейку с нуля, columnUnit равно cell, tabSize задаёт шаг табуляции, columnScope принимает source, display или null. После изменения переноса или сворачивания заново получите token. Для правок через оператор проверьте весь диапазон в before, включая свёрнутый текст.

1.0.1 · Для движения в пределах видимой области desktop_vim принимает H, M, L, 3H, 2L, zt, zz, zb, z<CR>, z., z-, <C-d>, <C-u>, <PageDown> и <PageUp>. Счётчик перед <C-d> или <C-u> задаёт шаг для вкладки. Поле desktop_editor.vimDetails.halfPageRows равно null при автоматическом шаге. Для команды нужна уже отображённая вкладка. Прокрутка и изменение высоты окна меняют token. После команды запросите актуальное состояние desktop_editor.

1.0.1 · desktop_vim принимает za, zc, zo, zA, zC, zO, zm, zr, zM, zR, zv, zj, zk и команды Ex foldopen и foldclose с диапазонами и необязательным ! для вложенных блоков. Используйте token из desktop_editor без confirm. В vimDetails поля foldCandidateCount и foldedCount показывают число доступных и свёрнутых блоков. Для подробностей запросите desktop_folds. После обновления списка блоков получите новый token.

1.0.1 · В desktop_page_session поле page.canPreview разрешает operation=preview с актуальным token, точным target и reviewed=true. Для локальных изображений, аудио и видео открывается закреплённая карточка в основном окне. Приостановленная вкладка не загружается. Для закрытых вкладок используйте desktop_closed_tabs и desktop_reopen с preview=true, сохраняя запись истории. Состояние доступно через desktop_hover, у видео отдельно дождитесь media.framePending=false. Для веб-страниц эти способы предпросмотра недоступны. В desktop_hover_control действие peek для локальной ссылки из Bases сохраняет отдельные путь и фрагмент. Не проверено.

1.0.1 · В desktop_publish для экспорта одной заметки поле edition.fileTitle сообщает, добавляется ли имя файла над текстом. В desktop_publish_control действие fileTitle принимает логическое enabled. Получить новый token после завершения подготовки, дождаться edition.printable для печати или прямого PDF. Действие pdfReset меняет только параметры PDF. Для сайта действие fileTitle недоступно. Не проверено.

1.0.1 · Отмена и повтор отметок задач в режиме чтения. desktop_note_markers с kind=task сообщает canUndo и canRedo, desktop_marker_control принимает taskHistory для следующего шага выбранного окна. Ожидает приёмки.

1.0.1 · Live Preview. Для вложенных заметок desktop_note_cards сообщает task.canUndo и task.canRedo, desktop_card_control принимает taskHistory для доступного шага в текущем редакторе и отдельном окне. Ожидает приёмки.

Win06/12/14 · Когда имя отсутствует, повторяется или номер относится к другой ревизии, desktop_base и desktop_base_embeds возвращают viewIndex=null. Поле highlightedView содержит выделенную с клавиатуры позицию с нуля либо null. Поле viewIssue описывает причину. Для списка запросите section=views. После перемещения выделения получите свежий token перед выбором через desktop_base_navigate с viewIndex или командой встроенной базы с operation=view. В приёмке сопоставить выделение с интерфейсом и отклонение устаревшего token.

Win13/14 · В desktop_slides поле number обозначает открытый слайд, highlightedNumber и items[].highlighted показывают выделение в обзоре. Нумерация с единицы. В desktop_slide_control операция highlight с number перемещает выделение, openHighlighted открывает выбранный слайд, back возвращает к исходному. scroll и scrollY относятся к показанной области. После каждого действия перечитать token и передать тот же view для отдельного окна.

Win08/13/14 · В режиме slide у desktop_slides каждая строка содержит links с полями span, label и target. Для перехода внутри текущего показа передать desktop_slide_control с operation=follow, row из items[].index и span из выбранной ссылки. Оба индекса с нуля. Передавать свежий token и тот же view. После действия прочитать number, warning и canReturn. При canReturn=true операция return возвращает слайд и прокрутку. Операция back по-прежнему закрывает обзор. Внешние ссылки через follow не открываются. Приёмка отложена.

Win08/13/14 · После follow поле pendingRevealRow в desktop_slides содержит индекс ожидающей прокрутки строки с нуля. После размещения строки значение становится null, можно читать scrollY. При canReturn доступен возврат в том числе внутри одного слайда. Поле truncated у строки обозначает служебное сообщение о достижении предела чтения. Такая строка не может быть целью перехода. Ожидает приёмки.

Win13/14 · В desktop_slides поле anchorRow указывает индекс строки, удерживаемой при изменении размеров изображений, формул и окна после перехода. После ручной прокрутки значение становится null. pendingRevealRow относится только к первоначальному размещению. Ожидает приёмки.

Win10/14 · Команды desktop_execute с id rebuild-search-index и cancel-search-index запускают и останавливают построение поисковых сигнатур в памяти. Доступны при включённом поиске. Команда refresh-index отвечает за обход каталога. В desktop_state поле indexEvents.searchBuild содержит state (idle, running, cancelling, cancelled, failed, complete), canStart, canCancel и progress. Счётчики total, visited, indexed, excluded, unreadable, changed и overLimit относятся к последнему запуску. При отмене промежуточные значения не отражают состав рабочего индекса. После завершения доступные документы без сигнатур проверяются обычным поиском. Приёмка отложена.

Win10/14 · desktop_state.indexEvents.searchStats возвращает счётчики последнего прохода общего поискового индекса, в том числе встроенных запросов или перестроения. Во время занятого индекса и до первого прохода возможен null. reads означает попытки чтения содержимого, skipped — документы, отсеянные сигнатурой, reused — повторно использованные маски после чтения. Для очень больших заметок повторно используется маска без отсева. indexed обозначает число документов в кеше, signatureBytes учитывает только битовые маски. Ожидает проверки.

В desktop_graph для тега из подписи связи Canvas добавлены sourceEdge и sourceEdgeRange. В openSource возвращаются edge и sourceEdgeRange. Строка и столбец UTF-16 считаются от единицы, start и end задают полуоткрытый диапазон байтов UTF-8 декодированной подписи от нуля. Не проверено.

В desktop_graph с part=links отдельная строка для каждого вхождения тега, включая YAML, текст заметки, карточки и подписи связей. occurrence отсчитывается от нуля в пределах пары файл и тег, occurrenceCount показывает число вхождений. Для openSource передавать index строки. Повторы не увеличивают вес связи.

Для surface=footer в desktop_backlinks доступны scrollY и maxScrollY в логических пикселях. В desktop_backlink_control операция scrollFooter принимает scrollY, ограничивает его текущей высотой прокрутки и требует готовой выдачи, актуального токена, пути и ревизии. Не проверено.

1.0.1 · В desktop_videos и снимке проигрывателя audioOutputActive сообщает, открыт ли аудиовыход на последнем кадре переносимого проигрывателя. Громкость и mute не влияют на значение. Во время паузы, ожидания первого кадра, предпросмотра, после завершения и в WebView2 возвращается null. Состояние устройства не подтверждает слышимость. Для наличия дорожки используйте hasAudioTrack, для выбора декодера — audioBackend.

1.0.1 · desktop_video_control принимает operation=seekPercent и целое percent от 0 до 100 при известном конце фрагмента. Доля отсчитывается от startMs до timelineEndMs. Пауза сохраняется. Значение 100 означает последнюю доступную позицию перед исключённой границей. WebView2 и переносимый декодер используют общий расчёт интервала одного выходного кадра. В desktop_video и desktop_videos поле lastSeekMs задаёт расчётную позицию для End, правого края шкалы и seekPercent=100. Поле sourceFps показывает частоту из метаданных или null. При неизвестной частоте для расчёта принято 24 выходных кадра в секунду. При переменной частоте и разных источниках метаданных фактический кадр может отличаться. Явная команда seek допускает любую метку внутри фрагмента. После завершения перемотки запросить desktop_video и прочитать timestampMs.

1.0.1 · desktop_page_session для приостановленного локального видео и список страниц сохранённой раскладки возвращают savedPlayback с positionMs, speedPercent, volumePercent и muted либо null. videoTime сохраняет исходные границы. Явная загрузка восстанавливает кадр на паузе. Для активного плеера используйте desktop_video.

1.0.1 · Отдельные аудиоокна в desktop_views сообщают audioWindow.resumeMs и canResume. При canResume операция resumeWindow принимает тот же path и session из playToken, что и playWindow. Она заменяет текущее воспроизведение и асинхронно сверяет сохранённый кадр с открытой записью. playWindow запускает с начала диапазона. Для проверки результата запросить desktop_playback. Просмотр раскладки в MCP и CLI включает resumeMs. При работающем видео продвижение позиции само по себе не сбрасывает токен списка раскладок. Запись и замена требуют совпадения полного снимка.

### Раскладки при воспроизведении

Для новой раскладки запросите desktop_layouts с current=true без snapshot. Сеанс запоминает позиции активных проигрывателей для одного просмотра. Передавайте полученный snapshot и актуальный token при постраничном чтении и подтверждении. Новый начальный запрос обновит позиции. Для замены отсчёт ведётся от открытия формы replace, общей с интерфейсом. После перемотки или смены фрагмента отмените замену и откройте её заново.

При непрерывном воспроизведении сохраняется просмотренная позиция. Прочие поля снимка сверяются повторно после подготовки окон к сохранению. Правило относится к запоминаемым вкладкам локального видео и отдельному окну аудио с совпадающим фрагментом. Проверка на целевых системах ожидается.

Win12/14 · cellLinks в отдельной и встроенной базе учитывает результаты file и asFile(), адреса HTTP и HTTPS из свойств. В смешанной ячейке проверяйте web у выбранного элемента. Для перехода к веб-странице нужны точные linkPath и linkFragment из текущей строки и reviewedWeb=true. Для локального файла reviewedWeb не передаётся. Эти же данные доступны через base:query format=json для сохранённой базы.

Win12/14 · В base_navigate и base_embed_control с operation=cellLink действие linkAction=show открывает панель даже для одной цели. При активном выделении передавайте linkRow и linkColumn текущей ячейки и её точный rowPath. Действия up, down, home и end перемещают linkPanel.cursor, абсолютный индекс с нуля в списке ссылок ячейки. next и previous выбирают начало соседней страницы. После изменения обновите токен. Для follow по-прежнему укажите linkIndex, linkPath и linkFragment явно. Само перемещение указателя ничего не открывает.

Win06/17 · Поле launchRelay в снимке строки состояния обозначает listening при регистрации канала, retrying при повторных попытках, inactive при отключённой маршрутизации. Отдельная сессия управления MCP запускается с inactive. Поле описывает только текущее окно и не подтверждает доставку отдельной команды.

Win06/17 · Поле vaultLease в снимке строки состояния показывает, удерживает ли данное окно блокировку активного хранилища. Значение false в выделенном процессе MCP не сообщает о состоянии других окон.

Win08/14 · Множественное выделение в чтении. Передайте desktop_reading_selection_control свежий token, тот же view, operation=selectRanges и массив ranges из 2–1024 пар anchor и head. Каждая пара задаёт непустой диапазон в байтах UTF-8 корневой заметки, конец исключён. Первая пара задаёт основное выделение и его направление. Фрагменты должны быть видимыми и не пересекаться. Для оформленного Markdown действуют ограничения в 32 диапазона, 64 КиБ суммарно, 128 строк на фрагмент и не более 1 000 000 при умножении числа отображаемых строк на число диапазонов. При ошибке сохраняется прежнее выделение. Для заметки «Я \*\*мир\*\*» с буквальными звёздочками передайте ranges=[{"anchor":13,"head":3},{"anchor":0,"head":2}]. Ожидаются selectedFragments=2 и обратное выделение слова «мир». Запросите desktop_reading_selection заново для selectedRuns и с selectedText=true для текста в порядке документа. Команда не меняет текст заметки и буфер обмена.

Win08/14 · После selectRanges и desktop_set_mode в режим редактирования сравните результат через desktop_editor. Если до перехода у редактора был один курсор, разделённые промежутком диапазоны переносятся с исходными байтовыми границами Markdown и направлением каждой пары. Первая пара остаётся активной. Если хотя бы два диапазона соприкасаются или у редактора уже несколько курсоров, прежние выделения редактора сохраняются. Для восстановления отдельных фрагментов вернитесь к чтению без редактирования и перемещения курсоров. Изменение выделения мышью или клавиатурой отменяет привязку к прежним парам.

Win13/14 · Когда desktop_suggestions возвращает skipped больше нуля, передайте issues=true и повторяйте чтение с теми же view, token и параметром issues, используя nextOffset и при необходимости itemOffset. У каждого элемента есть путь path, номер страницы page и причина reason. aliasHeader означает неполное чтение псевдонимов YAML, readNote — ошибку чтения заметки, matchNames — ошибку подготовки поиска по имени и псевдонимам. Для показа списка в развёрнутой панели используйте desktop_suggestion_control с operation=issuePage и page от нуля до issuePages минус один. Для скрытия передайте operation=hideIssues. После каждого действия обновите token. issuePage равен null, когда подробности скрыты. Страница совпадений сохраняется.

Win13/14 · Для просмотра непроверенной цели получите desktop_suggestions с issues=true, покажите страницу через issuePage и заново прочитайте список для свежего token. В desktop_suggestion_control передайте issues=true, абсолютный index записи из ответа, путь этой записи в target, путь и ревизию исходной заметки, тот же view и token. Доступны previewTarget, open, openTab, openRight, openDown и openWindow. В обычном режиме index по-прежнему относится к текущей странице совпадений. canOpenTarget показывает наличие заметки в индексе. Попытка чтения может вернуть ошибку, если файл недоступен.

Win16 · Для пары папок moveCandidates считает переносы по старому пути. При moveHint.copied=true в сравнении осталась одна строка переноса, а новый файл проверен в обеих папках. Повторные операции retries и retryRow не выбирают удаление. Для завершения используйте stageMove на старом пути, затем проверьте stagedMove, deleting, moveLinks и план перед применением. После изменения копии или исключений повторите сравнение.

Win16 · При interrupted=true и moveHint.copied=false перенос прервался до подтверждения копирования. stageMove добавляет оба шага в план. retryRow для нового пути добавляет только копирование. При moveRemovalBlocked=true удаление старой версии недоступно, проверьте исключения, черновики и содержимое обоих путей. Если направление удаления выбрано вручную, moveBlocked не разрешает применить план без необходимого копирования.

1.0.1 · В статусе vaultIdBound сообщает, настроен ли ID для старых ссылок. desktop_uri при явном выборе хранилища возвращает vaultMatch со значением name или id. После удаления привязки заново запросите предпросмотр. Привязка доступна в настройках файлов по поиску URI.

1.0.1 · В визуальном экспорте одной заметки операция pdfPreview формирует PDF без диалога сохранения. После busy=false режим pdfPreview и output=localPdf показывают edition.pdfPage, edition.pdfPages, edition.bytes и edition.pdf. Для переходов доступны previousPage и nextPage. Обновляйте token после каждого перехода. savePdfDialog сохраняет просмотренный документ через диалог выбора нового файла. pdfSettings возвращает к настройкам и освобождает копию.

1.0.1 · После inspectInstall поле installation.contents на всех платформах содержит complete, files, directories, extraFiles, extraDirectories и extraBinaries. complete означает завершение обхода. Для результата проверяйте также consistent и problems. Ограничения области указаны в DISTRIBUTION.md.

1.0.1 · desktop_updates возвращает recommendedUrl для однозначно рекомендованного пакета выпуска platformUpdate. Действие copyDownloadUrl записывает прямую ссылку GitHub в буфер обмена без скачивания. При отсутствии рекомендации ссылка равна null и действие не предлагается.

1.0.1 · desktop_tree_control для одной видимой заметки принимает exportNote и publishNote при наличии соответствующего noteActions. Обе команды переводят в desktop_publish в главном окне. Дождитесь busy=false. exportNote готовит локальную копию. publishNote фильтрует общий план по пути, сохраняя прежний выбор. В режиме files сверяйте selectedFiles и selectedOutsidePage, в том числе при активном фильтре. Для полной выборки используйте filter с category=selected и пустым value. Сеть не запускается.

Win04/13/14 · desktop_tree_control с openHistory открывает архив по точному пути выбранного файла. Для чтения версий отдельно вызвать desktop_archive с действием versions и тем же путём. Приёмка не проводилась.

Для desktop_archive с operation=paths доступен currentPath с точным путём от корня вместо query. Учитывается регистр исходного пути и нового имени по журналу. Повторять тот же фильтр с токеном при чтении страниц и возврате к paths. Для versions брать path из результата. Поле renamedTo служит только для поиска.

Win03/16 · При canMergeLine=true операции mergeLine и blockMergeLine применяются ко всему блоку, включая соседние строки. Прочитать предпросмотр перед записью. В смешанных блоках перенесённой заметки относительные ссылки требуют ручной проверки.

Win03/16 · На первой видимой строке каждого подходящего блока каждой страницы интерфейса mergeLineText содержит предложенный текст до обработки ссылок, с исходным завершающим LF при его наличии. Для остальных строк поле равно null. Смещение выдачи MCP не меняет расположение поля. Само предложение не меняет side или choice.

Win16 · В desktop_pair режимы merge и result возвращают pending. localOnly, peerOnly и uncertain в сумме дают total. Без общей версии все нерешённые блоки входят в uncertain. omissions пересекается с этими группами. nextPending, nextPeerEdit, nextUncertain и nextOmission открывают подходящий фрагмент без изменения решений. В плане stagedMerge.pending показывает разбивку строки, plan.selectedPending суммирует выбранные строки независимо от фильтра, включая совпадение результата с одной из исходных копий.

desktop_pair_control · filter=undecided учитывает поиск и показывает выбранные объединения с нерешёнными блоками. showUndecided сбрасывает поиск и открывает этот фильтр из плана или подтверждения. reviewPending по точному видимому path возвращает к первому неразобранному блоку после перепроверки. Дождаться busy=false, обновить токен и проверить mode и message. После правок снова пройти preview, stage и review.

Win08 · При вставке таблицы по размерам или передаче tsv курсор может находиться после маркера пустой цитаты или пустого пункта списка. После маркера списка нужен пробел или табуляция. При преобразовании TSV из заметки выделение полных строк сохраняет все поля буквально. Чтобы оставить таблицу внутри пункта списка или цитаты, начните выделение сразу после маркера и закончите в конце последней строки данных. Все продолжения должны иметь соответствующие отступы и маркеры.

Win09/13/14 · desktop_outline с format=wiki, markdown или obsidianUri возвращает ссылку без изменения буфера. В desktop_outline_control доступны copyWiki, copyMarkdown и copyObsidianUri. Для чтения и карточек использовать sourceAction=obsidianUri. Для результатов поиска доступны obsidianSectionUri и obsidianBlockUri. В редакторе команды copy-section-obsidian-uri и copy-block-obsidian-uri используют сохранённую заметку и существующие ID.

Win08/13/14 · desktop_editor_headings возвращает nested=true для заголовков в цитатах и пунктах списка. depth и ancestorLines учитывают родительские заголовки. end ограничен концом пункта или цитаты и ближайшим следующим заголовком того же или более высокого уровня внутри этого контейнера. Начало строки включает маркеры. Эти границы предназначены для навигации. Для переноса разделов сохраняется отдельная нумерация структуры. Приёмка впереди.

Win13/14 · Для закладки раздела в данных MCP nested указывает на заголовок внутри цитаты или пункта списка. occurrence отсчитывается от нуля отдельно для каждого сочетания trail и nested.

Win12/14 · section=groupChoices в отдельном и встроенном представлениях Bases выдаёт страницы items с полями value, count, visible и rank. count учитывает фильтры до лимита строк, visible отражает включение в ручной список, rank отсчитывается от нуля. Сохранённые пустые группы включены. При incompleteChoices=true список неполный. Для изменения используйте существующий план группировки с orderJson и предпросмотром.

Win12/14 · emptyGroupCount показывает число вручную добавленных групп без строк после фильтров до применения лимита. В section=groupChoices поле emptyBeforeRow указывает позицию заголовка такой группы перед строкой, начиная с нуля. Позиция, равная количеству строк, означает конец выдачи. При совпадении позиций порядок определяет rank. Для остальных групп поле равно null.

Win12/14 · Для desktop_base_plan с операцией grouping и desktop_range_plan с mode=setGrouping доступны groupFrom и groupTo. Обе позиции отсчитываются от нуля. Для ручного порядка используйте rank из section=groupChoices, включая пустые группы. Для автоматического порядка используйте index из полной выборки с incompleteChoices=false. При первом переносе сохраняется groupOrder со всеми текущими группами до ограничения строк. groupTo задаёт конечную позицию после перемещения. Пара передаётся отдельно от других параметров группировки. Используются обычный предпросмотр и проверка ревизии.

В 1.0.1 при создании представления через desktop_base_plan и desktop_range_plan доступен тип kanban. Проверить возврат типа после применения в отдельной и встроенной базе.

### Канбан в отдельной базе

В desktop_base с section=groupChoices используйте index видимой группы и её value. laneJson содержит сериализованное JSON-значение, включая кавычки для строк. Для пустого значения передайте строку null. Используйте актуальный token.

- desktop_base_plan с operation=createCard, index и laneJson готовит новую заметку в папке или с простым значением свойства. Проверьте create и text перед desktop_document_apply. Занятое имя отменяет применение.
- desktop_cell_plan с operation=moveCard принимает row, notePath, noteRevision, property без note., lane и laneJson. В lane передайте index группы. column пропустите. Для null проверьте удаление свойства. Перед записью просмотрите YAML.
- desktop_base_navigate с moveCardRow, rowPath, lane и laneJson открывает просмотр перемещения Markdown, Canvas или вложения между папками file.folder. Ответ dispatched сообщает об отправке команды. Файл остаётся на месте до подтверждения.

### Встроенный канбан

Для createCard и moveCard укажите path заметки с блоком, ownerRevision, embedRow и token снимка из desktop_base_embeds. В section=groupChoices берите index и value из того же блока. При переносе свойства через desktop_cell_plan передайте абсолютную строку row, notePath, noteRevision, property, lane и laneJson. Перед применением просмотрите изменения YAML и путь вложения. Для file.folder используйте desktop_base_embed_control с operation=moveFolderCard, row и token блока, index строки, path перемещаемого файла Markdown, Canvas или вложения, lane и laneJson. Эта команда открывает просмотр перемещения без записи.

В компактном канбане Canvas и во всплывающем предпросмотре emptyLanes.labels перечисляет пустые колонки по абсолютному номеру строки, перед которой они выводятся. Граница total относится к последней странице. emptyLanes.omitted показывает количество свёрнутых названий по той же границе. Во всплывающем предпросмотре presentation=kanban разрешает scroll с x и y.

### Выбор микрофона

В desktop_recorder поле microphones содержит сохранённый в памяти выбор selected, доступность canChange, список items, pending, message и token. Чтение состояния не опрашивает оборудование. В desktop_recorder_input передайте token и operation=scan. Дождитесь pending=false через desktop_recorder. Для выбора передайте новый token, operation=select и index из items с unique=true. Для возврата к системному устройству используйте operation=system без index. Эти операции не запускают запись.

### Формат записи

В desktop_recorder поля outputFormat, canSetFormat и formatToken описывают выбор формата для текущего хранилища. В desktop_recorder_format передайте token из formatToken и format со значением wav или flac. Настройка распространяется на следующее сохранение, включая восстановленный фрагмент. Во время записи, паузы и сохранения смена недоступна. Настройка не меняет ранее сохранённые вложения.

1.0.1 · desktop_vim принимает qa для начала, qA для дополнения, q для завершения записи, @a, 3@a и @@ для воспроизведения. Каждую команду отправлять отдельно с актуальным token из desktop_editor. В vimDetails.macros доступны recording, last и saved с именами и количеством шагов. Содержимое записей не возвращается. При изменении текста проверить общий before и after, затем повторить тот же запрос с confirm. Действуют обычные ограничения предложения на 4096 символов и защита YAML.

1.0.1 · Внутри записи desktop_vim поддерживает вызов другого макроса и команды Ex над текстом. Например, после qa, :s/old/new/g, j, q можно записать qb, 2@a, q. При записи команды выполняются сразу. Для каждой правки нужно отдельное подтверждение. Последующий вызов @b даёт один общий предпросмотр, включая обе замены. При изменении вложенной записи обновите token и запросите новый предпросмотр.

1.0.1 · desktop_vim принимает `<C-a>`, `<C-x>`, `3<C-a>`, а в визуальном выделении также `g<C-a>` и `2g<C-x>`. Запросить общий предпросмотр изменяемого диапазона, проверить before и after, затем подтвердить с тем же token. Действует ограничение предложения в 4096 символов.

1.0.1 · openFind при активном WebKit запрашивает текст всей отображённой страницы без ограничения текущим выделением. Во время получения снимка desktop_web сообщает busy и readerPending. После появления find получить новый token. Если WebKit недоступен или документ слишком велик, проверить message перед поиском по резервному тексту.

1.0.1 · В desktop_web поле message для известных уведомлений загрузки, режима чтения, поиска и сохранения следует языку интерфейса. После смены языка получить свежий token, если изменился текст уведомления. Для определения доступных операций использовать actions и флаги состояния. Системные сообщения могут оставаться на языке ОС.

1.0.1 · desktop_clip учитывает язык интерфейса при выдаче token. После переключения языка запросить состояние заново. Поля ruleStatus и error используют перевод доступных сообщений. В review сохранится показанный Markdown. Чтобы заново сформировать подписи в другом языке, вернитесь к редактированию и повторите просмотр.

1.0.1 · Кнопки в заголовке и внизу колонки Kanban используют одну операцию createCard. При планировании учитывается язык интерфейса. Проверяйте путь create в ответе. При смене языка между планированием и применением повторите план, если имя изменилось. Номера строк и индексы групп не зависят от наличия нижней кнопки.

1.0.1 · В строках desktop_base и desktop_base_embeds для cover.kind=remote доступны url и cacheState (notLoaded, loading, loaded, failed). Кэш отражает состояние в памяти окна. Для запроса загрузки передайте точное значение url в coverPath обычной команды openCover с актуальной строкой. Потребуется подтверждение адреса в приложении. Ответ dispatched не подтверждает получение изображения. Повторно запросите состояние строки. Просмотр данных и CLI сами запросов к серверу обложки не отправляют.

1.0.1 · imageCells в CLI и MCP содержит локальные пути и HTTP(S). В MCP imageCellStates даёт состояния по столбцам с внешними изображениями, imagePages — start, size и total для длинных галерей. Для desktop_base_navigate передать imageRow, rowPath, imageColumn и imageStart, для desktop_base_embed_control — operation=imagePage, index, path, imageColumn и imageStart. Начало кратно четырём, после перехода перечитать токен. Для загрузки через openCover передать точный URL из imageCells в coverPath. Требуется подтверждение в окне.

1.0.1 · desktop_canvas_base_view принимает openCover (номер строки внутри страницы с нуля) и coverPath (точный URL из covers либо видимых images в cellStyles) вместе с path, revision, sampleId и viewIndex. inspectOnly=true возвращает cacheState без запроса к сети и диалога. Для загрузки требуется подтверждение пользователя. Нельзя одновременно менять страницу или представление.

1.0.1 · В состоянии Vim previousVisual содержит anchor и head в символах от начала документа и linewise. Значение null означает отсутствие доступного выделения. Команда gv восстанавливает область или меняет её с текущей. Положение и направление входят в токен. Для следующей команды перечитайте состояние.

1.0.1 · desktop_views.windowStates возвращает compositorPlaced, layoutOffsetEstimated и layoutOffset. Когда точные координаты недоступны на Wayland или монитор временно не определён, restoreOffset равен null. При наличии размеров layoutOffset содержит расчётное смещение для сохранения, layoutOffsetEstimated равен true. Без доступных экранов используется [0, 0]. В desktop_layouts у дисплеев и прогнозов размещения compositorPlaced=true означает подбор размера по выбранному экрану. Фактическое положение определяет система. При изменении списка экранов повторно прочитайте токен.

1.0.1 · desktop_suggestions возвращает codeBlock. При true текст находится в блоке кода, individualOnly=true и batchCount=0. Перед поштучной вставкой проверить canLink и replacement. Разметка остаётся текстом и не добавляет цель в исходящие ссылки или граф.

1.0.1 · desktop_tree показывает canOpenExternal для поддерживаемых строк. В desktop_tree_control передайте operation=openExternal, свежий token, точный path и при необходимости view вынесенного окна. Можно передать один видимый Markdown, Canvas, Bases, PDF, изображение, аудио или видео. При выполнении заново проверяются путь и состояние редакторов. Возможен отказ при активном редактировании или изменении файла. dispatched означает передачу запроса ОС. Для показа в папке используйте revealSystem.

1.0.1 · desktop_drop_text поддерживает documents с 1–256 разными путями документов относительно хранилища в порядке вставки. Нужен включённый файловый менеджер. Передать token и view редактора и offset в символах Unicode. Для встраиваний добавить embed=true. С documents нельзя передавать text или html. Результат перечитать через desktop_editor. Если хоть одна цель недоступна, вставка целиком отменяется.

Для переноса карточки со списком через desktop_cell_plan используйте moveCard с laneJson, содержащим JSON целевой группы из groupChoices. Например, для двух значений передайте строку «["А","Б"]». Для удаления свойства используйте строку «null». В ответе плана проверьте notes и changes перед подтверждением. Режим действует для отдельной и встроенной базы.

1.0.1 · Сводки таблиц Bases. desktop_base и desktop_base_embeds возвращают section=summaryDefinitions с uses. В desktop_base_plan и desktop_range_plan добавлены renameSummary и removeSummary. После подтверждения сверить определения, uses и итоги во всех затронутых представлениях. Не проверено.

1.0.1 · В исходящих ссылках is:wiki отбирает группы с вики-ссылками, is:inline с обычными Markdown-ссылками, is:reference со ссылками по определению. Признаки можно сочетать и исключать через минус. Условия относятся ко всей группе и могут выполняться на разных вхождениях. Поле context: ищет фразу без учёта регистра в пределах строки среди 28 символов перед ссылкой или 38 после неё. Подпись и адрес самой ссылки в этот поиск не входят. Счётчик и номера вхождений сохраняются. В desktop_reference_control задайте panel=outgoing и operation=filter. Для первого совпадения desktop_references возвращает contextPage для параметра page операции details и contextOccurrence для occurrence. Нумерация с нуля, без фильтра по контексту оба значения равны null.

Win06 · В 1.0.1 для сопоставления с командами палитры close-left и close-right используйте desktop_close_neighbors с side=left или side=right, scope=group и preview=true. Укажите активную вкладку нужной группы из desktop_views. В предпросмотре сравните count, pages и graphs с меню вкладки. При изменении состава или порядка вкладок получите список заново.

Win17 · Для отдельной заметки desktop_publish_control принимает operation=printFonts и enabled=true или false с актуальным token. Проверьте edition.printFonts через desktop_publish, дождитесь printable и выберите pdfPreview либо printDialog. Параметр фиксирует шрифты в момент включения и не меняет HTML из part=html, его htmlBlake3 и содержимое сетевой публикации. Для возврата к настройкам из просмотра PDF выполните pdfSettings.

Win05/15 · В desktop_settings для header добавлено style с полями sizePx, weight и justify. В lineWidth доступны automatic, reset и themeWidth. Для desktop_set_setting передайте текущую числовую строку в expected, а в value число строкой либо auto. В предпросмотре CSS поля beforeFile и afterFile показывают параметры темы до учёта ручной ширины.

Win05/14/15 · В desktop_settings у lineWidth и в beforeFile/afterFile предпросмотра CSS поле marginsPx содержит отступы темы в пикселях в порядке сверху, справа, снизу, слева. null означает штатные отступы представления. Настройка ширины вручную не меняет эти отступы.

Win05/08/14/15 · В desktop_settings у header.style поля border и borderWidthPx показывают нормализованное CSS-значение и толщину нижней границы, у lineWidth доступно foldingOffsetPx. Предпросмотр CSS включает эти три поля в beforeFile и afterFile. Если тема не задаёт значение, поле равно null.

Win05/14/15 · В header.style.border и в beforeFile/afterFile поле border сохраняет тип линии CSS, например 3px dashed #123456ff. Отключённые границы возвращаются как none. Формат --list-bullet-border не менялся.

Win14/17 · desktop_publish возвращает comparisonSource. Для подготовленного из CLI сетевого плана lastVerifiedUpload означает сравнение с последней подтверждённой отправкой или пустым списком, если её ещё не было. Обычная подборка использует lastOutput. Передача пароля, отправка и снятие сайта остаются ручными.

## Каталог тем 1.0.1

В desktop_settings параметр colorTheme показывает активную палитру и список установленных тем. Для переключения передавайте default или точное значение name:Имя из choices. Значение custom доступно только для чтения. Настройка действует на все хранилища и сохраняет фрагменты CSS. Параметр theme отвечает за светлый, тёмный и системный режимы. Приёмка ожидается.

### Управление темами через CSS

В desktop_css_colors передайте themeName из списка themes настройки colorTheme, чтобы получить сохранённую палитру и её экспорт без применения и без CSS-фрагментов. Без themeName возвращается действующее оформление. В theme.layer указано installed или effective. Для постраничного просмотра повторяйте имя и pageToken.

В desktop_preview_css_colors используйте operation=themeInstall, themeName, необязательную themeVersion и один source либо transferToken с форматом css. В 1.0.1 при установке в локальный профиль записывается CSS темы с комментариями. Поле sourceBytes в записи изменения каталога показывает размер сохранённого текста в байтах. Тема и включённые фрагменты разбираются вместе, применяются поддерживаемые стили. Установка активирует тему во всех хранилищах. Для переключения и удаления передайте operation=themeSelect или themeRemove и themeName без CSS. Пустое имя при выборе возвращает стандартную палитру. Удаление активной темы также возвращает стандартную палитру.

Проверьте catalog.beforeActive, catalog.afterActive, catalog.changes, items и issues. Изменения каталога включают резерв пользовательской палитры и смену версии без изменения цветов. В замечания входят ошибки пересчёта включённых фрагментов. Для desktop_apply_css_colors повторите параметры предпросмотра, добавьте его token и reviewed=true. При изменении CSS, версии, имени или каталога нужен новый просмотр. Исходные файлы тем не изменяются.

### Меню файла в быстром переходе

В desktop_quick_control передайте operation=fileMenu, точный path строки и актуальный token из desktop_quick. Меню открывается в главном окне. Для активного файла есть команда quick-file-menu. В desktop_picker сверяйте fileMenuPath, fileMenuStale и fileAction у строк. Фильтруйте через desktop_filter, после обновления списка передайте index и свежий token в desktop_choose. Доступны rename, move, bookmark, revealTree и операции с путями и ссылками. Переименование, перенос и закладка открывают отдельные формы. Закрыть меню можно через desktop_dismiss.

Меню файла также предлагает openDuplicate, openRight, openDown, openWindow, openHistory, openExternal, exportNote, publishNote, mergeNote, duplicateNote, requestTrash, requestAttachmentCopy и requestAttachmentTrash в зависимости от типа документа и включённых модулей. Используйте fileAction из текущей выдачи. Ответ desktop_choose включает результат обработчика. Для duplicateNote закрытой заметки state=pending означает запуск фонового копирования. Проверяйте завершение в desktop_state и обновлённом дереве. Операции с вложениями и перенос в корзину требуют отдельного подтверждения. Подготовка публикации не запускает сетевую передачу.

Win14 · Для закладок активной группы прочитать desktop_bookmarks в главном окне или с view активной вкладки отдельного редактора. Поле tabs.count показывает число подходящих вкладок до исключения повторов. В desktop_bookmark_control передать operation=tabs, token, tabsToken из tabs.token и тот же view. При editing прочитать form и элементы через desktop_bookmarks. Сохранение отдельной командой apply с reviewed=true и свежим token. При unchanged добавлять нечего. При смене окна, группы или порядка целей обновить оба токена. Не проверено.

Win13/14 · Для закладки под курсором запросить desktop_bookmarks с cursor=true. В отдельном редакторе передать view выбранной вкладки, включая связанную заметку. Поле cursor содержит путь, номер строки от единицы и token. В desktop_bookmark_control передать тот же view, token от списка, cursorToken из cursor.token и operation=heading или block. Для block нужен существующий ^id на строке. Команда не добавляет идентификатор в Markdown. Перед apply проверить form.current и цели через pending=true. Если исходная заметка изменилась, закрыть форму командой cancel и выбрать цель заново.

Win10/13/14 · В desktop_graph взять actions нужного узла. В desktop_graph_control передать operation, index, свежий token и тот же window. copyWiki и copyMarkdown задают формат независимо от настройки, copyLink следует настройке. copyUri и copyObsidianUri копируют адрес документа. bookmarkFile открывает форму в главном окне, продолжить через desktop_bookmarks и desktop_bookmark_control без view. fileMenu открывает меню в главном окне, продолжить через desktop_picker. После перестроения или закрытия графа меню нужно открыть заново. Доступность зависит от типа файла и включённых модулей. Приёмка не проводилась.

Win10/13/14 · fullParagraph использует тот же выбор результата и разбиение по байтам UTF-8, что и fullMatch в desktop_backlinks, desktop_search и desktop_query_blocks. Соответствующие команды копирования принимают part=fullParagraph. Возвращается исходная разметка блока с LF в пределах одной заметки или одного поля Canvas. При смене ревизии или пересечении границы блока полного абзаца нет. В расширенной выдаче обратных ссылок contextClipped обозначает неполное окружение, matchedClipped относится к самому совпадению.

Win13/14 · desktop_tags_control с operation=rename, index и target открывает предпросмотр изменения ветки во всех заметках, включая исключённые из поиска. Для move передать имя родителя в target, пустая строка переносит в корень. Без target открывается форма. Использовать свежий token из desktop_tags и тот же view. Дождаться form.busy=false. В desktop_tags с section=renameFiles прочитать все страницы файлов, включая Canvas. Пока form.reviewedPages меньше form.fieldPages, читать section=renameFields, проверить текст неизвестных полей и подтвердить через reviewFields с pageToken и reviewed=true. После каждого подтверждения обновлять token через desktop_tags. Для applyRename нужны reviewed=true, planToken из формы и при объединении merge=true. cancelRename закрывает форму. recoverTags загружает прерванный журнал, форму recovery проверить до применения. Запись в фоне, проверить итог по форме и обновлённым строкам.

В 1.0.1 команда duplicateNote через desktop_tree_control для закрытой заметки запускает фоновое копирование, ожидает результат и возвращает createdPath и state=saved. Это относится также к дереву отдельного окна. После ответа обновите desktop_tree. Команда requestTrash открывает в главном окне desktop_recovery с panel=noteTrash. Дождитесь phase=confirm, проверьте путь и ревизию, передайте confirmNoteTrash, актуальный token и confirmCount=1. При появлении редактора или смене ревизии запросите план заново. Для открытой заметки используйте действие подтверждения её редактора. В быстром переключателе desktop_choose по-прежнему может вернуть state=pending.

В 1.0.1 desktop_references для раскрытой группы outgoing передаёт destination. Состояние resolved содержит путь, create указывает возможный путь для предложения создать заметку, ambiguous возвращает count. Также предусмотрены web, uri и unresolved. При обновлении индекса перечитайте панель и token. В desktop_status поле outgoingSaved отражает сохранённую версию, outgoingCurrent — количество вхождений в текущем тексте редактора без промежуточного ввода IME. На время расчёта или при недоступном счётчике outgoingCurrent равно null. Подсчёт не зависит от выделения, фильтра панели и закрепления другой заметки.

1.0.1 · В desktop_tree_control операция moveToFolder принимает token, path и необязательный view. Выберите строку с canRename=true. Для группы передайте путь одной из выделенных строк. Отдельное окно передаёт запрос главному. Дождитесь поиска папок в desktop_picker, выберите строку и проверьте подставленный путь в desktop_rename. Файлы при выборе не перемещаются. Для явного назначения без поиска используйте rename с destination.

1.0.1 · В desktop_settings у fontSize поле value содержит фактический размер в пикселях. Поле source принимает manual, theme или default. В themePx возвращается размер темы или null. Передайте текущее value в expected. Новое числовое значение 10–32 задаёт ручной размер даже при совпадении с темой. Значение auto переключает на размер темы или стандартные 16 px. У --font-text-size в desktop_preview_css_colors есть manualPx, beforePx и afterPx для каждого режима.

1.0.1 · В desktop_settings у гарнитур поле effectiveFamily показывает активную гарнитуру слота, themeVariable — имя переменной, themeFamilies — доступные локально варианты из темы. В моноширинном режиме заметка использует слот кода. В desktop_css_colors правила имеют kind=fontFamily. В desktop_preview_css_colors beforeFamilies и afterFamilies отражают разрешённые локально шрифты темы до и после изменения. Ручной выбор остаётся первым.

1.0.1 · В desktop_css_colors для --bold-modifier указан тип fontWeightDelta, для --font-weight, --bold-weight и шкалы от --font-thin до --font-black — fontWeight. В desktop_preview_css_colors поля beforeWeights и afterWeights включают обычный и жирный текст, а также значения для шести уровней заголовков. Явный --bold-weight имеет приоритет над добавкой к весу родителя. Результат ограничен интервалом 1–1000.

Win12/14 · В заголовке Bases кнопка «Создать заметку по фильтрам» открывает предпросмотр пути и YAML. Esc и «Отмена» закрывают его без записи. desktop_base возвращает itemReview для открытого предпросмотра обычной базы. Для отдельного плана используйте desktop_base_plan с operation=createItem, path и свежим token. Можно указать name без пути и content. Для встроенной базы передайте путь заметки, embedRow, ownerRevision и токен блока. Проверьте create, text и partialFilters. При true часть условий не перенесена. После подтверждения через desktop_document_apply поле path указывает созданную заметку. Повторно запросите данные базы и содержимое заметки. Отдельная операция createCard сохраняет выбор колонки Kanban.

Win14/16 · В открытой панели синхронизации desktop_pair.transferState содержит paused и generation. Если состояние профиля недоступно, значение равно null и передача заблокирована. Операции desktop_pair_control pauseTransfers и resumeTransfers требуют свежий token. После переключения повторно прочитайте desktop_pair. Выбор отдельных строк через pauseRow и resumeRow сохраняется. Возобновление не применяет план автоматически.

Win14/16 · desktop_sync_history без идентификатора перечисляет окна истории CheKak Sync текущего сеанса хранилища. offset и limit до 10 применяются только к списку окон. С historyWindow возвращаются версии на текущей странице, выбранный и предыдущий номера в виде строк, флаги loading, failed, locked, controlsAvailable и canReadText. Для desktop_sync_history_control передавайте тот же historyWindow и свежий token. Операции page и chunk используют index с нуля, select принимает строку version из видимого списка. compare сравнивает с предыдущей версией, text возвращает исходный текст в окне, refresh выбирает последнюю версию, lock блокирует зашифрованный архив, close закрывает окно. После действия снова прочитайте состояние. При loading=true дождитесь окончания загрузки. Ключ, абсолютный путь и включение передачи текста недоступны через MCP.

Win14/16 · Действие remoteHistory в desktop_pair_control с текущим token и точным path из actions видимой строки Markdown открывает окно входа CheKak Sync. Новое окно можно найти в desktop_sync_history. При loginRequired разрешено только закрытие, пароль и ключ вводятся вручную. Блокировка сбрасывает сеанс и доступ к тексту. Ожидает приёмки.

Win14/16 · В desktop_sync_history поле restoreReview отражает ручное подтверждение восстановления на сервере. В этот момент controlsAvailable=false. Поле restoredVersion показывает номер последней подтверждённой сервером записи в этом окне. MCP не может начать или подтвердить восстановление. Перед отправкой запроса доступ к тексту отключается.

Win14/16 · В списке CheKak Sync действие remoteDeleted без path открывает ручной вход. В desktop_sync_history доступны deletedBrowser, deletedNotes, deletedMore и canReturnToDeleted. Для deletedOpen передайте строку deletion видимой записи в поле version. Операции deletedNext, deletedFirst и deletedBack открывают следующую страницу, начало списка и страницу исходной записи. После смены заметки разрешение на чтение текста нужно включить заново.

Win13/14 · desktop_suggestions и desktop_suggestion_control работают при непустом фильтре исходящих ссылок в обоих окнах. После смены запроса перечитайте token. Поле batchKeyboardPaused в данных групповой правки показывает, что после ввода запроса клавиши навигации управляют ссылками. Tab возвращает к выбору строк.

Win09/13/14 · В desktop_tree запросите metadataIndex по индексу строки на возвращаемой странице с актуальным token. Для отдельного окна укажите тот же view. Поле entryMetadata содержит bytes, createdMs и modifiedMs. Время дано в миллисекундах Unix. Размер папки, неподдерживаемые даты и недоступные сведения возвращаются как null. Для строки с canPreview=true используйте desktop_tree_control с операцией preview и точным path. Карточка доступна через desktop_hover в том же окне.

Win11/14 · В diagramActions добавлены exportCanvasPng, exportCanvasSvg, exportSelectionPng, exportSelectionSvg и варианты с суффиксом WithImages. Использовать текущие path, revision и stepToken как token, для WithImages нужен diagramImageToken. Путь назначения выбирает пользователь в системном диалоге. Сопоставлять jobId с diagramJob.id и дождаться saved, failed или cancelled. Содержимое буфера обмена сохраняется. Приёмка ожидается.

desktop_canvas_options · Передавать path, revision, options.token в token. pngOpen открывает параметры, pngViewport, pngPrivacy, pngLogo и pngImages переключают флаги, pngZoom циклически меняет масштаб от авто через 25–400%. После каждого действия обновить desktop_canvas, options.pngExport и токен. pixels содержит пару размеров либо null при превышении лимита. pngCancel закрывает панель, pngSave открывает локальный выбор файла и возвращает jobId.

desktop_canvas_options с operation=help и options.token открывает справку. desktop_canvas возвращает help как пары клавиш и действий, options.helpOpen отражает видимость. Закрытие через close со свежим токеном. Для drag, duplicate, resize и updateDrag в desktop_canvas_nudge задавать constrain и disableSnap на каждом шаге. Первый ограничивает ось перемещения или сохраняет пропорции, второй отключает сетку и объекты для текущего шага. По умолчанию оба false. Запись после проверки через movePreview.

В desktop_canvas у узлов resizeHandles содержит top, bottom, left, right, topLeft, topRight, bottomLeft, bottomRight с viewport-координатами. Для карточек меньше 32 px по любой оси объект пуст. resizeHandle сохранён для нижнего правого угла. Для resize начинать внутри выбранной области вне точек связей и подписей. movement.preview.handle отражает захваченную границу. Применяется тот же порядок подтверждения movePreview. При изменении размера рамки группы вложенные карточки остаются на месте.

desktop_canvas.groupJump · В desktop_canvas_options передавать path, revision, groupJump.token в token. groupOpen открывает список, groupFilter принимает однострочный filter до 256 символов, groupNext и groupPrevious переключают страницы по шесть элементов. После каждого шага обновлять groupJump. Для groupChoose использовать groupIndex из видимых items, это индекс узла с нуля. groupClose отменяет выбор. При composing дождаться завершения ввода.

Win13/14 · Запуск презентации. Вызвать desktop_slides без token для активной заметки, в отдельном окне передать view. При phase=closed и canStart=true сверить path и передать desktop_slide_control с operation=start, полученным token и тем же view без номера и координат. Учитывается текущий текст с несохранёнными правками. Запуск не сохраняет заметку. После запуска заново прочитать desktop_slides для получения токена показа. При canStart=false завершить ввод или операцию, выбрать вкладку заметки и обновить состояние. Проверка на кандидате ещё не проводилась.

Win09/13/14 · Аудио. Для активного источника desktop_playback возвращает запрошенные startMs и endMs (null до конца файла), canSkip, skipSeconds и volumeStepPercent. В desktop_playback_control передавать path и session. Операции skipBackward и skipForward доступны при canSkip и сдвигают позицию на 10 секунд исходного звука внутри отрезка, сохраняя паузу. После перехода получить новую session и дождаться загрузки. Операции volumeUp и volumeDown меняют громкость на 10 процентных пунктов. Все четыре операции принимают только path, session и operation. При detach выбранный отрезок передаётся в audioWindow. Проверка на кандидате ещё не проводилась.

Win09/14/17 · Для аудио и видео explicitTime отличает запрошенный фрагмент #t=0 от целого файла при одинаковых startMs=0 и endMs=null. Поле добавлено в описание запуска медиа, элементы desktop_media_embeds и desktop_videos, активный desktop_playback и audioWindow. Для окна оно относится к выбранному фрагменту следующего запуска. После clearSegment проигрываемый и выбранный диапазоны могут различаться.

Win08/09/14 · В desktop_link_completions, предпросмотре вставки и списке ссылок формы свойств draftAlias=true означает, что вариант взят из несохранённого текста другой открытой заметки. targetRevision остаётся ревизией файла на диске. Перед выбором проверяются актуальность YAML и ревизия. Если вкладка закрыта или изменена, запросить подсказки заново. Выбор псевдонима не сохраняет целевую заметку.

Win08/09/14 · desktop_link_completions, предпросмотр вставки и подсказки ссылок в свойствах возвращают draftFragment для заголовков и существующих ID блоков в несохранённой целевой заметке. firstLine и lastLine относятся к снимку редактора, targetRevision — к сохранённому файлу. Изменение текста цели, отмена правок и закрытие черновика требуют обновления подсказок. Для вставки ID в другой файл сначала сохранить целевую заметку и обновить запрос.

Win08/13/14 · В desktop_link_completions для тегов tagNoteCount считает заметки Markdown, tagDraftCount показывает, сколько из них учтено по несохранённому тексту других редакторов. tagCanvasCount отдельно считает сохранённые холсты. В вариантах тегов формы свойств соответствующие поля называются noteCount, draftCount и canvasCount. Повторные совпадения в одном файле учитываются один раз. В подсказки входят только явно встречающиеся имена тегов, включая вложенные. Если все совпадения получены из исключённых файлов, вариант отмечен excluded.

Win11/13/14 · В подсказках тегов tagCanvasDraftCount у desktop_link_completions и canvasDraftCount в форме свойств показывают число холстов, где тег встретился в несохранённом поле. Это часть tagCanvasCount и canvasCount соответственно. При изменении двух разных полей одного холста он учитывается один раз. Для двух разных черновиков одного поля используется сохранённый текст этого поля. Снимки, относящиеся к устаревшей ревизии файла, пропускаются.

1.0.1 · В desktop_videos и снимке плеера audioStatus описывает звук последнего кадра. Переносимый плеер сообщает starting до первых отсчётов, active при воспроизведении, noTrack при подтверждённом отсутствии дорожки, unavailable при нехватке данных или недоступном способе воспроизведения, noSamples при завершении без отсчётов известной дорожки, deviceError при ошибке устройства, decoderError при ошибке декодера, stalled при остановке вывода и ended при завершении звука до окончания видео. При паузе, ожидании кадра и неизвестном состоянии возвращается null. WebView2 сообщает noTrack или null, без предположений о состоянии устройства. Громкость и mute не влияют на статус. Ошибка звука сама по себе не означает failed для видео.

В 1.0.1 desktop_suggestions возвращает targetTitle для подписи кнопки. У заметок из разных папок подписи могут совпадать. Используйте полный путь target и проверяйте replacement перед связыванием. В блоке кода вставленная разметка останется текстом.

В desktop_suggestions поле draft указывает на несохранённый текст источника. При draft=true поле revision обозначает исходную дисковую ревизию, а startByte и endByte относятся к снимку редактора. Можно искать, выбирать, переходить к вхождению и просматривать цель. В активном редакторе у отдельных результатов возможно canDraftLink=true. Для вставки передайте в desktop_suggestion_control операцию draftLink, свежий token, path, revision, index, target, точный replacement и тот же view. Ответ state=checking содержит id фоновой проверки. Запрашивайте desktop_suggestions в той же панели и заметке без старого token. Сопоставьте lastDraftLink.id с ответом. Значение lastDraftLink.state=drafted означает правку в редакторе, error означает отказ с пояснением в error. В окне хранится последняя операция. Пока идёт проверка, повторная вставка в этом окне недоступна. Для отмены используйте обычную отмену редактора. Автосохранение продолжает работать по настройкам. Для черновика недоступны прямая запись через link, групповая замена и предпросмотр исходной заметки с диска. После изменения текста или сохранения заново запросите состояние и token.

В режиме pdfPreview инструмент desktop_publish возвращает в edition.actualSheetMm ширину и высоту текущего листа PDF в миллиметрах с учётом поворота. edition.pdf.sheetMm содержит заданные размеры. edition.sheetMatches сравнивает их с допуском 1 мм по каждой оси. Если измерение невозможно, actualSheetMm и sheetMatches равны null. Для следующей страницы запросите состояние заново после nextPage. Поля и масштаб содержимого остаются заданными параметрами. Приёмка отложена.

Win14 · desktop_bookmarks с cursor=true возвращает cursor.selectionCount, cursor.ranges и cursor.rangesTruncated. В ranges до 100 пар номеров строк, начиная с 1, обе границы включены. В cursor.token входят все диапазоны, включая не показанные. Для desktop_bookmark_control с heading или block передайте cursorToken. Если хотя бы одно выделение не удалось разрешить, форма не открывается. Одна уникальная цель открывает создание или редактирование. Для нескольких целей пропускаются уже добавленные закладки, при отсутствии новых возвращается unchanged. Проверить состав формы через pending=true до применения. Для существующих ID записи в Markdown нет. Ожидает приёмки.

Win13/14 · При выборе одного блока без ID команда block может вернуть форму с form.blockInsertion. Поля path, line, byteOffset и text содержат путь, номер строки с единицы, смещение UTF-8 с нуля и точную вставку в буфер редактора. После просмотра для apply требуются свежий token, reviewed=true и insertBlockId=true. Для обычной закладки insertBlockId=true отклоняется. Правка участвует в отмене редактора и обычном автосохранении. Результат saved относится к закладке. При ошибке сохранения профиля ID может остаться в редакторе, сообщение об ошибке укажет на это. Обновить desktop_bookmarks перед повтором. Не проверено.

Win08/13/14 · В списке действий источника desktop_note_markers и desktop_note_cards для строки заголовка доступны headingLink, headingEmbed, headingUri, headingObsidianUri и при включённых закладках bookmarkHeading. Эти значения sourceAction явно адресуют заголовок, включая строки с ^id. Обычный bookmark сохраняет приоритет блока. URI доступен для сохранённого источника. Форма desktop_bookmarks возвращает form.readingSource с path и revision исходной заметки. Учитывается версия отображённого текста с несохранёнными изменениями. При current=false отмените форму и выберите источник снова. Ожидает приёмки.

### 1.0.1 · Импорт сочетаний и конфликты на всех платформах

В предпросмотре displayKeys соответствует порядку acceptedKeys. keyIndices хранит исходные позиции с нуля. Для отклонённого списка свыше 16 сочетаний problems содержит диапазон от index до lastIndex включительно.

В списке desktop_conflicts поле revision относится к базе редактора. diskRevision относится к текущим байтам, diskState принимает present, missing или unavailable. При отсутствии читаемой версии diskRevision равно null. При изменении этих полей запросить список заново перед inspect, switchConflict или recoverLinked. Недоступность не подтверждает удаление.

В desktop_panels поле centerWidth описывает область между боковыми панелями. activeContentWidth учитывает также связанные панели, деление на группы и заголовки стопки вкладок. Значения приведены в логических пикселях. В desktop_commands фильтр key: сопоставляет русскую букву и соответствующую физическую клавишу английской раскладки.

В desktop_bookmarks для папки, запроса поиска, графа, веб-адреса и распознанных Canvas или Bases поля targetModule и targetModuleEnabled показывают настройку и состояние необходимого модуля. При отсутствии дополнительного требования значения равны null. Изменение переключателей требует обновить токен списка. Доступность модуля сама по себе не подтверждает наличие файла.

В desktop_recovery для Linux и macOS replacementFolders.kind может быть exchange. Сравниваются одноимённые файлы в указанной папке и её родителе. У exchange нет специального имени .prepared. В desktop_layouts причины blankInput и unavailableWindow относятся к отдельному окну, path пуст.

### 1.0.1 · поиск сочетаний

Для чтения desktop_shortcuts параметр chord принимает переносимую запись, обозначения текущей системы и соответствующую клавишу русской раскладки. Например, Ctrl+З соответствует Ctrl+P. На macOS для палитры подходит ⌘З. Совместно с category=conflicts проверяется конфликт указанной клавиши. В chordInfo.key возвращается переносимое имя распознанного сочетания. Для редактирования используйте точное значение keys. Масштаб interfaceZoomPercent доступен в настройках всех пяти систем. Нативная сверка ожидается.

### 1.0.1 · Снимки Bases

В desktop_archive после versions и preview для .base ответ содержит base=true, canvas=false и fieldPages. Прочитайте baseFields с теми же path, index и последним token, начиная с offset=0. Включайте страницу с пустым перечнем полей. После reviewReady и явного подтверждения пользователя доступны restoreCopy или restoreCopyAs с reviewed=true. Для restoreCopyAs укажите свободный относительный путь .base в destination. При смене снимка проверку проходят заново. Для .canvas сохранена операция canvasFields. Отдельный сервер чтения Markdown не получает доступ к архиву.

### 1.0.1 · Выделение в читалке

desktop_web с links=true и selectedText=true возвращает только целые ссылки в выделении. matchingLinks задаёт число записей после фильтрации. Сохраните параметры и token при запросе nextOffset. Внутри записи selectionRange отсчитывается от начала выделения в байтах UTF-8. Поля range и index относятся ко всей странице. Для follow и revealLink передавайте исходные index и url. Фильтрация по выделению сохраняет заблокированные ссылки с признаком blocked.

desktop_web_control с copyMarkdown заменяет буфер обмена экранированным текстом выделения и допустимыми ссылками. Разметка источника и изображения не загружаются. При selectionRequired=true для save и clip требуется явное выделение. Для всей страницы используйте selectAll и обновите token.

В настройках ширины themeWidthCss хранит выражение темы. Для ch, vw и процентов themeWidth не содержит фиксированного размера. В описании CSS доступны widthCss и widthFraction для относительной доли панели.

### 1.0.1 · Вложенные свойства и отказ запуска веб‑движка

В desktop_properties флаг valuesOnly указывает на ограниченный режим вложенного YAML. Используйте точный путь из property и нулевой индекс item для скаляра. Для списка укажите существующий индекс с нуля. Доступны set и editHere. Аналогичный флаг добавлен к полям в чтении и на боковой панели. Для вложенной ячейки базы используйте путь из noteKeys при наличии колонки вида note.team.name. Предпросмотр, повторное подтверждение и проверка версии обязательны.

В desktop_web флаг engineFailed означает сбой запуска WebView2. При наличии действия reader его вызов повторно запрашивает страницу в режиме текста. В desktop_video этот флаг сохраняет причину перехода на FFmpeg, даже когда поле failed уже сброшено. Для текущего состояния используйте backend, failed и message.

В desktop_extensions операция commands с id установленного пакета возвращает команды главного окна, bindingId, hotkeys, pinned, module, moduleEnabled, enabled и unavailableReason. Для сфокусированной заметки в отдельном окне или связанного представления передайте view из desktop_views. Поле host принимает main или window. На следующих страницах сохраняйте id, view и token. Смена цели требует повторного запроса с нулевого смещения. Операция не вызывает команд. В capabilities перечислены appearance, modules и соответствующие события. Виджет modules возвращает только ключи настроек и логические значения enabled.

При просмотре правки ячейки Bases поле valuesOnly обозначает вложенный YAML. Создавать поля можно внутри существующей группы, последний ключ группы удалить нельзя. Объекты состояния в desktop_videos, desktop_video и ответах управления воспроизведением содержат player, location, visible, engineFailed, explicitTime, startMs и endMs. Окно и видимость фиксируются при запросе. Если плеер ещё не вернул состояние, в списке остаётся state=null. Копирование временной ссылки возвращает отдельный результат.

Для вложенного YAML valuesOnly обозначает ограниченный режим. Для переименования учитывайте canRename и canRenameHere. Допустимы операции с элементами существующего списка. В desktop_property_list следуйте canAddProperty, canAppend, canRemoveItem и canMoveItem. Индексы MCP начинаются с нуля. Выбор имени открывает переименование. В интерфейсе Ctrl или Cmd с кликом запускает поиск, если он доступен. Для переноса используйте moveItem. Любое изменение цели требует обновления token.

В ограниченном режиме YAML доступны convertProperty, convertHere, convert и перестановка полей через moveProperty или moveHere без индекса элемента. Учитывайте canMoveProperty в списке. Цель to задаётся с нуля в полном списке полей. Перемещаться можно только внутри непрерывной группы соседних полей. При пустом скалярном поле canAppend разрешает ввод первого текстового значения.

Для вложенного YAML valuesOnly сохраняется как признак ограниченного режима. Проверяйте canAddProperty и canRemoveProperty. В desktop_property_list_control операция removeProperty с field открывает форму подтверждения. Новое поле принимает путь с точками внутри существующей группы. Удаление последнего ключа группы запрещено. В Bases предусмотрен отдельный предпросмотр.

Каталог показывает isGroup и canBeginRename. При массовом переименовании вложенного свойства укажите полный новый путь в той же группе. Изучите список затрагиваемых заметок и зависимостей до подтверждения. Ссылки в запросах и столбцы Bases сохраняют прежние имена.

### Восстановление свойств в 1.0.1

При постраничном просмотре массового переименования в режиме restore записи note включают recoveryState и needsRestore. Состояния original, applied, draft, conflict и unavailable обозначают исходную ревизию, ревизию после операции, черновик, конфликт и недоступность. Только для applied выставляется needsRestore. Эти поля не заменяют подтверждение просмотра. Для диапазонов Bases значение draft в states означает пропуск заметки с сохранением журнала. Аналогичный просмотр без записи доступен в CLI через properties:recovery format=json.
